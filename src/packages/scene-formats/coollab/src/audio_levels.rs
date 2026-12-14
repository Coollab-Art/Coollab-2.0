//! Audio Levels: how loud each band of frequencies of the audio heard is, one Number per band its
//! UiNode holds. Placed, like a Math Expression, as a scene it makes, which no project holds: its
//! bands belong to its UiNode, so two placements never share them. Each band is a stable id - its
//! pins' - and a name; its center and its width are inputs, values its UiNode sets, so changing a
//! band's center or width recompiles nothing, while adding, removing, renaming or reordering one
//! changes the pins.

use crate::built_in::{
    ATTACK_INPUT, FLOOR_INPUT, RELEASE_INPUT, downmixed_audio, heard_audio, smoothing_inputs,
    spectrum_of,
};
use compiler::BoundSlots;
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirBandAmplitude, HirSmoothedLevel, StateSpec};
use compiler::pin::{OutputPin, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::prelude::*;
use scene_format::{Scene, SceneFormat, SceneHashes, SceneId};
use serde::{Deserialize, Serialize};
use slots::prelude::{FrequencyValue, NumberValue, Value};
use slots::{
    AcceptedEncodings, EditingSpec, Encoding, InputSlot, InputSlotContract, Interface, LeafType,
    OutputSlot, OutputSlotContract, ProducedEncoding, Scale, SlotId, ValueType,
};
use std::fmt;
use std::num::NonZeroUsize;
use std::sync::{Arc, OnceLock};
use tasks::TaskContext;
use utils::{Error, FloatBits, OptionExt, Result, session_hash, user_error};

/// What an Audio Levels UiNode holds: its bands, in order.
#[derive(Clone, Derivative, Serialize, Deserialize)]
#[derivative(Debug, Hash, PartialEq)]
#[serde(from = "StoredAudioBands")]
pub struct AudioBands {
    bands: Vec<AudioBand>,
    /// The id the next band added takes: past every id a band of it ever had, so a wire left on
    /// a removed band's pin never lands on a new one.
    next_id: BandId,
    /// The scene it makes, made once however many times its pins are asked for: shared by its
    /// clones, and made anew by an edit, which makes new bands.
    #[serde(skip)]
    #[derivative(Debug = "ignore", Hash = "ignore", PartialEq = "ignore")]
    scene: Arc<OnceLock<Result<Scene>>>,
}

/// [`AudioBands`] as a document stores them: a `next_id` it wrote is raised past its bands' ids, so
/// a document edited by hand or merged never hands a new band an id one of them has.
#[derive(Deserialize)]
struct StoredAudioBands {
    bands: Vec<AudioBand>,
    next_id: BandId,
}

impl From<StoredAudioBands> for AudioBands {
    fn from(stored: StoredAudioBands) -> Self {
        let raised = Self::new(stored.bands);
        let next_id = raised.next_id.max(stored.next_id);
        Self { next_id, ..raised }
    }
}

/// A band of an Audio Levels UiNode: what its pins are named by, its name, and where it starts.
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct AudioBand {
    pub id: BandId,
    /// Its output's label.
    pub name: String,
    /// The default of its center input, in hertz.
    pub center_in_hertz: FloatBits<f64>,
    /// The default of its width input, in octaves: the same width means the same interval at any
    /// center.
    pub width_in_octaves: FloatBits<f64>,
}

/// A band of an Audio Levels UiNode, which its pins' ids are made of: kept as it is renamed or
/// moved, so its wires, its values and its MIDI mappings stay on it. Unique within its UiNode only.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(transparent)]
pub struct BandId(pub u32);

impl fmt::Display for BandId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Where a band added without one starts: 1 kHz, an octave wide.
const ADDED_CENTER_IN_HERTZ: f64 = 1000.0;
const ADDED_WIDTH_IN_OCTAVES: f64 = 1.0;

/// The range of frequencies people hear, in hertz.
const LOWEST_HEARD_IN_HERTZ: f64 = 20.0;
const HIGHEST_HEARD_IN_HERTZ: f64 = 20_000.0;

impl Default for AudioBands {
    /// Volume, over all that is heard, then the bass, the mids and the highs.
    fn default() -> Self {
        let bands = [
            ("Volume", LOWEST_HEARD_IN_HERTZ, HIGHEST_HEARD_IN_HERTZ),
            ("Bass", LOWEST_HEARD_IN_HERTZ, 250.0),
            ("Mids", 250.0, 4000.0),
            ("Highs", 4000.0, HIGHEST_HEARD_IN_HERTZ),
        ];
        let bands: Vec<AudioBand> = (bands.into_iter().zip(0..))
            .map(|((name, lowest, highest), id)| {
                AudioBand::between(BandId(id), name, lowest, highest)
            })
            .collect();
        Self::new(bands)
    }
}

impl AudioBands {
    /// Of `bands`, in order, the next band added taking an id past theirs.
    pub fn new(bands: Vec<AudioBand>) -> Self {
        let next_id = (bands.iter().map(|band| band.id.0 + 1).max()).unwrap_or(0);
        Self {
            bands,
            next_id: BandId(next_id),
            scene: Arc::default(),
        }
    }

    pub fn bands(&self) -> &[AudioBand] {
        &self.bands
    }

    pub fn band(&self, id: BandId) -> Option<&AudioBand> {
        self.bands.iter().find(|band| band.id == id)
    }

    /// The same bands and a band `name` after them, at 1 kHz, an octave wide; and its id. Without
    /// a name, "Band <n>", `n` its place among them, or the first after it no band is named.
    pub fn with_band_added(&self, name: Option<&str>) -> (Self, BandId) {
        let id = self.next_id;
        let name = match name {
            Some(name) => name.to_owned(),
            None => (self.bands.len() + 1..)
                .map(|number| format!("Band {number}"))
                .find(|name| self.bands.iter().all(|band| band.name != *name))
                .unwrap_or_default(),
        };
        let mut bands = self.bands.clone();
        bands.push(AudioBand {
            id,
            name,
            center_in_hertz: FloatBits(ADDED_CENTER_IN_HERTZ),
            width_in_octaves: FloatBits(ADDED_WIDTH_IN_OCTAVES),
        });
        let added = Self {
            bands,
            next_id: BandId(id.0 + 1),
            scene: Arc::default(),
        };
        (added, id)
    }

    /// The same bands without `id`. An error for a band it does not hold, and for its last band:
    /// with no output, it would give nothing to show.
    pub fn with_band_removed(&self, id: BandId) -> Result<Self> {
        let index = self.index_of(id)?;
        if self.bands.len() == 1 {
            return Err(
                user_error!("Audio Levels keeps at least one band").fix("delete the node instead")
            );
        }
        let mut bands = self.bands.clone();
        bands.remove(index);
        Ok(self.with_bands(bands))
    }

    /// The same bands, `id` named `name`. An error for a band it does not hold.
    pub fn with_band_renamed(&self, id: BandId, name: &str) -> Result<Self> {
        let mut bands = self.bands.clone();
        let band = (bands.iter_mut().find(|band| band.id == id)).ok_or_else(|| no_band(id))?;
        band.name = name.to_owned();
        Ok(self.with_bands(bands))
    }

    /// The same bands, `id` moved to `index` among them, the last place past their end. An error
    /// for a band it does not hold.
    pub fn with_band_moved(&self, id: BandId, index: usize) -> Result<Self> {
        let from = self.index_of(id)?;
        let mut bands = self.bands.clone();
        let band = bands.remove(from);
        bands.insert(index.min(bands.len()), band);
        Ok(self.with_bands(bands))
    }

    fn with_bands(&self, bands: Vec<AudioBand>) -> Self {
        Self {
            bands,
            next_id: self.next_id,
            scene: Arc::default(),
        }
    }

    fn index_of(&self, id: BandId) -> Result<usize> {
        (self.bands.iter().position(|band| band.id == id)).ok_or_else(|| no_band(id))
    }

    /// Its pins: per band, its center and its width in, then the floor, the attack and the release,
    /// and the audio heard; a Number out per band.
    pub fn interface(&self) -> Result<Interface> {
        Ok(self.scene()?.interface().ready_or_error()?.as_ref().clone())
    }

    /// The scene a graph places for it. Its id, and what its compiles are cached by, are a hash of
    /// its bands, for the session: no project stores it, and two UiNodes of the same bands share
    /// its compile - each keeping its own levels, a state per call.
    pub fn scene(&self) -> Result<Scene> {
        let made = self.scene.get_or_init(|| {
            let hash = session_hash(self);
            Ok(Scene::from_source(
                SceneId::from_raw(hash),
                "Audio Levels",
                SceneHashes::of_whole_source(hash),
                AudioLevelsScene {
                    bands: self.bands.clone(),
                },
            ))
        });
        made.clone()
    }
}

/// The error of an edit of the band `id`, which its Audio Levels does not hold.
fn no_band(id: BandId) -> Error {
    user_error!("Audio Levels has no band {id}").fix("pick one of its bands")
}

impl AudioBand {
    /// The band `name` from `lowest` to `highest` hertz: centered between them on a logarithmic
    /// axis, as wide as the octaves between them.
    fn between(id: BandId, name: &str, lowest: f64, highest: f64) -> Self {
        Self {
            id,
            name: name.to_owned(),
            center_in_hertz: FloatBits((lowest * highest).sqrt()),
            width_in_octaves: FloatBits((highest / lowest).log2()),
        }
    }

    /// The id of its output, its level.
    pub fn output_id(&self) -> Result<SlotId> {
        SlotId::new(format!("band_{}", self.id))
    }

    /// The id of its center input.
    pub fn center_id(&self) -> Result<SlotId> {
        SlotId::new(format!("band_{}_center", self.id))
    }

    /// The id of its width input.
    pub fn width_id(&self) -> Result<SlotId> {
        SlotId::new(format!("band_{}_width", self.id))
    }

    /// Its center and its width in, at its defaults: the center over what people hear, moved by
    /// multiplying it; the width up to all of it, about 10 octaves.
    fn inputs(&self) -> Result<[InputSlot; 2]> {
        let center = InputSlot::new(InputSlotContract::new(
            self.center_id()?,
            LeafType::single(ValueType::Frequency),
            AcceptedEncodings::only(Encoding::Frequency),
        ))
        .with_label(Some(format!("{} center", self.name)), None)
        .with_default(
            Value::Frequency(FrequencyValue(self.center_in_hertz.0)),
            EditingSpec {
                scale: Scale::Logarithmic {
                    drag_log_speed: None,
                },
                ..EditingSpec::of_soft_range(LOWEST_HEARD_IN_HERTZ, HIGHEST_HEARD_IN_HERTZ)
            },
        );
        let width = InputSlot::new(InputSlotContract::new(
            self.width_id()?,
            LeafType::single(ValueType::Number),
            AcceptedEncodings::only(Encoding::Number),
        ))
        .with_label(Some(format!("{} width (octaves)", self.name)), None)
        .with_default(
            Value::Number(NumberValue(self.width_in_octaves.0)),
            EditingSpec::of_soft_range(
                0.0,
                (HIGHEST_HEARD_IN_HERTZ / LOWEST_HEARD_IN_HERTZ).log2(),
            ),
        );
        Ok([center, width])
    }

    /// Its level out, labelled its name.
    fn output(&self) -> Result<OutputSlot> {
        let contract = OutputSlotContract::new(
            self.output_id()?,
            LeafType::single(ValueType::Number),
            ProducedEncoding::AtRuntime,
        );
        Ok(OutputSlot::new(contract).with_label(Some(self.name.clone()), None))
    }
}

/// The scene of the bands of an Audio Levels UiNode.
#[derive(Debug)]
struct AudioLevelsScene {
    bands: Vec<AudioBand>,
}

impl SceneFormat for AudioLevelsScene {
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        let mut inputs = Vec::with_capacity(2 * self.bands.len() + 4);
        for band in &self.bands {
            inputs.extend(band.inputs()?);
        }
        inputs.extend(smoothing_inputs()?);
        inputs.push(InputSlot::of_inherited_role(heard_audio()));
        let outputs = (self.bands.iter().map(AudioBand::output)).collect::<Result<_>>()?;
        Ok((Interface { inputs, outputs }, Vec::new()))
    }

    /// One spectrum of the audio heard, downmixed; per band, its amplitude in it, its level in dB
    /// mapped from the floor to full scale onto 0..1, smoothed from the last step's in a state
    /// named by its id, so a rename or a move keeps it.
    async fn build_graph(
        &self,
        _scene_name: &str,
        bound: &BoundSlots,
        _: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        let (interface, _) = self.interface()?;
        let mut graph = HirGraph::new();
        let (parameters, _) = graph.declare_parameters_by_id(&interface.inputs, &bound.types)?;
        let parameter = |id: &SlotId| -> Result<OutputPin<TypedAtConstruction>> {
            (parameters.get(id).cloned())
                .with_internal_context(|| format!("Audio Levels has no input `{id}`"))
        };
        let shared = |id: &str| parameter(&SlotId::new(id)?);
        let (floor, attack, release) = (
            shared(FLOOR_INPUT)?,
            shared(ATTACK_INPUT)?,
            shared(RELEASE_INPUT)?,
        );
        let (samples, sample_rate) = downmixed_audio(&mut graph)?;
        let spectrum = spectrum_of(&mut graph, samples);
        for band in &self.bands {
            let amplitude = {
                let mut amplitude =
                    HirBandAmplitude::new().labeled(format!("{} amplitude", band.name));
                amplitude.spectrum.connect(spectrum);
                amplitude.sample_rate.connect(sample_rate.clone())?;
                amplitude.center.connect(parameter(&band.center_id()?)?)?;
                amplitude
                    .width_in_octaves
                    .connect(parameter(&band.width_id()?)?)?;
                graph.add_node(amplitude)
            };
            let state = StateSpec::<DtyNumber>::new(
                StateId::named(&format!("band {}", band.id)),
                NonZeroUsize::MIN,
                HirGraph::of_constant(Value::Number(NumberValue(0.0))),
            );
            let level = {
                let mut level = HirSmoothedLevel::new().labeled(band.name.clone());
                level.amplitude.connect(amplitude);
                level.previous.connect(state.read(&mut graph, 1));
                level.floor_in_decibels.connect(floor.clone())?;
                level.attack.connect(attack.clone())?;
                level.release.connect(release.clone())?;
                graph.add_node(level)
            };
            state.write(&mut graph, level);
            graph.add_output(band.output_id()?.as_str(), level);
        }
        Ok((graph, Vec::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::Dimension;

    /// Per band, its center and its width in, and its level out; then the shared inputs and the
    /// audio heard.
    #[test]
    fn its_pins_are_derived_from_its_bands() {
        let bands = AudioBands::default();
        let interface = bands.interface().unwrap();
        assert_eq!(interface.outputs.len(), 4);
        let positional = interface.positional_inputs().count();
        assert_eq!(positional, 4 * 2 + 3);
        assert_eq!(interface.inputs.len(), positional + 1);
        let labels: Vec<_> = (interface.outputs.iter())
            .map(|output| output.label(Dimension::Two).to_string())
            .collect();
        assert_eq!(labels, ["Volume", "Bass", "Mids", "Highs"]);
    }

    /// A band renamed or moved keeps the ids of its pins, which its wires and values are on.
    #[test]
    fn a_band_keeps_its_pins_ids_renamed_or_moved() {
        let bands = AudioBands::default();
        let bass = BandId(1);
        let pins_of = |bands: &AudioBands| {
            let band = bands.band(bass).unwrap();
            [band.output_id(), band.center_id(), band.width_id()].map(Result::unwrap)
        };
        let before = pins_of(&bands);
        let edited = (bands.with_band_renamed(bass, "Low end"))
            .and_then(|bands| bands.with_band_moved(bass, 3))
            .unwrap();
        assert_eq!(pins_of(&edited), before);
        let ids: Vec<_> = (edited.interface().unwrap().outputs.iter())
            .map(|output| output.contract.id.clone())
            .collect();
        assert_eq!(ids.last(), Some(&before[0]));
    }

    /// A band added never takes the id of one removed before, so a wire left on a removed band's
    /// pin never lands on it.
    #[test]
    fn a_band_added_takes_an_id_no_band_had() {
        let bands = AudioBands::default();
        let (bands, added) = bands.with_band_added(Some("Kick"));
        let bands = bands.with_band_removed(added).unwrap();
        let (_, added_again) = bands.with_band_added(Some("Kick"));
        assert_ne!(added_again, added);
    }

    /// A band added without a name is named after its place, never repeating a name it has.
    #[test]
    fn a_band_added_without_a_name_takes_one_no_band_has() {
        let band = |id, name: &str| AudioBand::between(BandId(id), name, 100.0, 200.0);
        let bands = AudioBands::new(vec![band(0, "Band 2"), band(1, "Band 3")]);
        let (bands, added) = bands.with_band_added(None);
        assert_eq!(
            bands.band(added).map(|band| band.name.as_str()),
            Some("Band 4")
        );
    }

    /// A document's `next_id` behind its bands' ids is raised past them.
    #[test]
    fn a_stored_next_id_is_raised_past_its_bands() {
        let stored = serde_json::to_value(AudioBands::default()).unwrap();
        let mut stored = stored.as_object().unwrap().clone();
        stored.insert("next_id".to_owned(), serde_json::json!(0));
        let bands: AudioBands = serde_json::from_value(stored.into()).unwrap();
        let (_, added) = bands.with_band_added(None);
        assert!(bands.bands().iter().all(|band| band.id != added));
    }

    /// Its center and its width sit between its ends on a logarithmic axis: a band of 20 Hz-20 kHz
    /// centered near 632 Hz, about 10 octaves wide.
    #[test]
    fn a_band_between_two_frequencies_is_centered_between_them_on_a_log_axis() {
        let band = AudioBand::between(BandId(0), "Volume", 20.0, 20_000.0);
        assert!((band.center_in_hertz.0 - 632.46).abs() < 0.01);
        assert!((band.width_in_octaves.0 - 9.966).abs() < 0.001);
    }

    #[test]
    fn editing_a_band_it_does_not_hold_or_removing_its_last_is_an_error() {
        let bands = AudioBands::default();
        assert!(bands.with_band_removed(BandId(99)).is_err());
        assert!(bands.with_band_renamed(BandId(99), "x").is_err());
        assert!(bands.with_band_moved(BandId(99), 0).is_err());
        let one = AudioBands::new(bands.bands()[..1].to_vec());
        assert!(one.with_band_removed(BandId(0)).is_err());
    }
}
