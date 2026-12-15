//! Audio Levels: how loud each band of frequencies of the audio heard is, one Number per band its
//! UiNode holds. Placed, like a Math Expression, as a scene it makes, which no project holds: its
//! bands belong to its UiNode, so two placements never share them. Each band is a stable id - its
//! pins' - and a name; its center and its width are inputs, values its UiNode sets, so changing a
//! band's center or width recompiles nothing, while adding, removing, renaming or reordering one
//! changes the pins. See `365-Audio Levels.md`.

use crate::built_in::{
    ATTACK_INPUT, FLOOR_INPUT, RELEASE_INPUT, SPECTRUM_HIGHEST_FREQUENCY_IN_HERTZ,
    SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ, downmixed_audio_and_rate, heard_audio, smoothing_inputs,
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
use slots::prelude::{FrequencyValue, NumberValue, Value, band_center_and_width};
use slots::{
    AcceptedEncodings, EditingSpec, Encoding, InputSlot, InputSlotContract, Interface, LeafType,
    OutputSlot, OutputSlotContract, ProducedEncoding, Scale, SlotId, ValueType,
};
use std::num::NonZeroUsize;
use std::sync::{Arc, OnceLock};
use tasks::TaskContext;
use utils::{Error, FloatBits, OptionExt, Result, internal_error, session_hash, user_error};

/// What an Audio Levels UiNode holds: its bands, in order.
#[derive(Clone, Derivative, Serialize, Deserialize)]
#[derivative(Debug, Hash, PartialEq)]
pub struct AudioBands {
    bands: Vec<AudioBand>,
    /// The scene it makes, made once however many times its pins are asked for: shared by its
    /// clones, and made anew by an edit, which makes new bands.
    #[serde(skip)]
    #[derivative(Debug = "ignore", Hash = "ignore", PartialEq = "ignore")]
    scene: Arc<OnceLock<Result<Scene>>>,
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

utils::hex_id!(
    /// A band of an Audio Levels UiNode, which its pins' ids are made of: kept as it is renamed
    /// or moved, so its wires, its values and its MIDI mappings stay on it. Unique within its
    /// UiNode only: drawn at random for a band added, so two people adding one at once never draw
    /// the same, and a wire left on a removed band's pin never lands on a new one.
    BandId,
    "band"
);

/// A band to add to an Audio Levels UiNode ([`AudioBands::with_band_added`]), an octave wide.
#[derive(Clone, Debug)]
pub struct NewBand {
    /// Without one, "Band <n>", `n` its place among the bands, or the first after it no band is
    /// named.
    pub name: Option<String>,
    pub center_in_hertz: f64,
}

impl Default for NewBand {
    /// Unnamed, at 1 kHz.
    fn default() -> Self {
        Self {
            name: None,
            center_in_hertz: 1000.0,
        }
    }
}

/// The width of a band added.
const ADDED_WIDTH_IN_OCTAVES: f64 = 1.0;

impl Default for AudioBands {
    /// Volume, over all that is heard, then the bass, the mids and the highs. Their ids are fixed,
    /// 0 to 3, unlike an added band's: they are made with their UiNode, by one person, and the same
    /// in every UiNode, so two of them share their compile until one is edited.
    fn default() -> Self {
        let bands = [
            (
                "Volume",
                SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ,
                SPECTRUM_HIGHEST_FREQUENCY_IN_HERTZ,
            ),
            ("Bass", SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ, 250.0),
            ("Mids", 250.0, 4000.0),
            ("Highs", 4000.0, SPECTRUM_HIGHEST_FREQUENCY_IN_HERTZ),
        ];
        let bands: Vec<AudioBand> = (bands.into_iter().zip(0..))
            .map(|((name, lowest, highest), id)| {
                AudioBand::between(BandId::from_raw(id), name, lowest, highest)
            })
            .collect();
        Self::new(bands)
    }
}

impl AudioBands {
    /// Of `bands`, in order.
    pub fn new(bands: Vec<AudioBand>) -> Self {
        Self {
            bands,
            scene: Arc::default(),
        }
    }

    pub fn bands(&self) -> &[AudioBand] {
        &self.bands
    }

    pub fn band(&self, id: BandId) -> Option<&AudioBand> {
        self.bands.iter().find(|band| band.id == id)
    }

    /// The same bands and `band` after them, as `id`, drawn at random by the caller ([`BandId`]).
    /// An error for an `id` a band already has.
    pub fn with_band_added(&self, id: BandId, band: NewBand) -> Result<Self> {
        if self.band(id).is_some() {
            return Err(internal_error!(
                "adding the band {id} to an Audio Levels that already has one"
            ));
        }
        let name = match band.name {
            Some(name) => name,
            None => (self.bands.len() + 1..)
                .map(|number| format!("Band {number}"))
                .find(|name| self.bands.iter().all(|band| band.name != *name))
                .unwrap_or_default(),
        };
        let mut bands = self.bands.clone();
        bands.push(AudioBand {
            id,
            name,
            center_in_hertz: FloatBits(band.center_in_hertz),
            width_in_octaves: FloatBits(ADDED_WIDTH_IN_OCTAVES),
        });
        Ok(Self::new(bands))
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
        Ok(Self::new(bands))
    }

    /// The same bands, `id` named `name`. An error for a band it does not hold.
    pub fn with_band_renamed(&self, id: BandId, name: &str) -> Result<Self> {
        let mut bands = self.bands.clone();
        let band = (bands.iter_mut().find(|band| band.id == id)).ok_or_else(|| no_band(id))?;
        band.name = name.to_owned();
        Ok(Self::new(bands))
    }

    /// The same bands, `id` moved to `index` among them, the last place past their end. An error
    /// for a band it does not hold.
    pub fn with_band_moved(&self, id: BandId, index: usize) -> Result<Self> {
        let from = self.index_of(id)?;
        let mut bands = self.bands.clone();
        let band = bands.remove(from);
        bands.insert(index.min(bands.len()), band);
        Ok(Self::new(bands))
    }

    fn index_of(&self, id: BandId) -> Result<usize> {
        (self.bands.iter().position(|band| band.id == id)).ok_or_else(|| no_band(id))
    }

    /// Its pins: per band, its center and its width in, then the floor, the attack and the release,
    /// and the audio heard; a Number out per band.
    pub fn interface(&self) -> Result<Interface> {
        Ok(self
            .made_scene()?
            .interface()
            .ready_or_error()?
            .as_ref()
            .clone())
    }

    /// The scene a graph places for it, identified as `id`: its placement's own. Each
    /// placement keeps its own levels, a state per call.
    pub fn scene(&self, id: SceneId) -> Result<Scene> {
        Ok(self.made_scene()?.with_id(id))
    }

    /// The scene it makes, made once however many times it is asked for. What its compiles are
    /// cached by is a hash of its bands, for the session: no project stores it. So is its id,
    /// which [`Self::scene`] replaces by its placement's.
    fn made_scene(&self) -> Result<Scene> {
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
        let (center_in_hertz, width_in_octaves) = band_center_and_width(lowest, highest);
        Self {
            id,
            name: name.to_owned(),
            center_in_hertz: FloatBits(center_in_hertz),
            width_in_octaves: FloatBits(width_in_octaves),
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
                ..EditingSpec::of_soft_range(
                    SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ,
                    SPECTRUM_HIGHEST_FREQUENCY_IN_HERTZ,
                )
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
                (SPECTRUM_HIGHEST_FREQUENCY_IN_HERTZ / SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ).log2(),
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
        let (samples, sample_rate) = downmixed_audio_and_rate(&mut graph)?;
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
            // Seeded with no level, which the smoothing takes the first level heard for.
            let state = StateSpec::<DtyNumber>::new(
                StateId::named(&format!("band {}", band.id)),
                NonZeroUsize::MIN,
                HirGraph::of_constant(Value::Number(NumberValue(-1.0))),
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
        let bass = BandId::from_raw(1);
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

    /// A band added under an id as large as a drawn one gets pins of its own; under an id a band
    /// already has, it is refused, which would give two bands the same pins.
    #[test]
    fn a_band_added_gets_pins_of_its_id_and_no_id_a_band_has() {
        let bands = AudioBands::default();
        let kick = BandId::from_raw(u64::MAX);
        let kick_band = NewBand {
            name: Some("Kick".to_owned()),
            ..NewBand::default()
        };
        let bands = bands.with_band_added(kick, kick_band).unwrap();
        let output = bands.band(kick).unwrap().output_id().unwrap();
        let interface = bands.interface().unwrap();
        assert_eq!(interface.outputs.len(), 5);
        assert_eq!(
            interface.outputs.last().map(|last| &last.contract.id),
            Some(&output)
        );
        assert!(bands.with_band_added(kick, NewBand::default()).is_err());
        assert!(
            bands
                .with_band_added(BandId::from_raw(1), NewBand::default())
                .is_err()
        );
    }

    /// A band added without a name is named after its place, never repeating a name it has.
    #[test]
    fn a_band_added_without_a_name_takes_one_no_band_has() {
        let band = |id, name: &str| AudioBand::between(BandId::from_raw(id), name, 100.0, 200.0);
        let bands = AudioBands::new(vec![band(0, "Band 2"), band(1, "Band 3")]);
        let added = BandId::from_raw(2);
        let bands = bands.with_band_added(added, NewBand::default()).unwrap();
        assert_eq!(
            bands.band(added).map(|band| band.name.as_str()),
            Some("Band 4")
        );
    }

    #[test]
    fn editing_a_band_it_does_not_hold_or_removing_its_last_is_an_error() {
        let bands = AudioBands::default();
        assert!(bands.with_band_removed(BandId::from_raw(99)).is_err());
        assert!(bands.with_band_renamed(BandId::from_raw(99), "x").is_err());
        assert!(bands.with_band_moved(BandId::from_raw(99), 0).is_err());
        let one = AudioBands::new(bands.bands()[..1].to_vec());
        assert!(one.with_band_removed(BandId::from_raw(0)).is_err());
    }
}
