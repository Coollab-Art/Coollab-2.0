//! The built-in scenes of what the audio sounds like, as functions of a number Plot draws, each of
//! an argument from 0 to 1: Spectrum, the level of each frequency on a logarithmic axis from
//! [`SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ`] to [`SPECTRUM_HIGHEST_FREQUENCY_IN_HERTZ`], smoothed as
//! Audio Levels smooths its bands, and Waveform, the samples of the window heard, from its oldest
//! to its newest. Each hears the audio its caller passes (`InheritedRole::Audio`) through one
//! window, its channels downmixed. Audio Levels builds on the same analysis (`audio_levels.rs`).

use super::{Audience, BuiltInScene, function_of_a_number};
use compiler::CodeEnvironment;
use compiler::hir_graph::{ErasedHirNode, HirGraph};
use compiler::ir::{
    HirBundle, HirBundleMember, HirEmptyBuffer, HirSmoothedLevels, HirSpectrum, HirValueFunction,
    RowLayout, StateSpec, ValueFunctionType,
};
use compiler::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
use compiler::table::{HirAudioWindow, HirDownmix};
use runtime::operations::prelude::*;
use slots::prelude::{DurationValue, NumberValue, Value};
use slots::{
    AcceptedEncodings, ArchetypePart, Bundle, ByDimension, EditingSpec, Encoding, Form,
    InheritedRole, InputKind, InputSlot, InputSlotContract, Interface, LeafOutput, LeafType,
    Member, OutputSlot, OutputSlotContract, Role, Scale, SlotId, SlotType, Table, TimeEncodingUnit,
    ValueType, audio_sample_rate_id, audio_table,
};
use std::num::{NonZeroU32, NonZeroUsize};
use std::time::Duration;
use utils::Result;

pub(super) const SPECTRUM: BuiltInScene = BuiltInScene {
    id: "audio.spectrum",
    label: "Spectrum",
    categories: &[],
    keywords: &["fft", "frequencies", "equalizer", "analyzer"],
    // The numbers are checked by `the_spectrum_description_s_numbers_hold`.
    description: Some(
        "The level of a frequency, on a log scale, from 20 Hz at 0 to 20 kHz at 1: 1 kHz is at about 0.57, and each octave 0.1 further. Tip: draw it with Bars, or wire it straight into a shape or an image to draw its curve.",
    ),
    interface: spectrum_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    hir_node: |_| spectrum(),
};

pub(super) const WAVEFORM: BuiltInScene = BuiltInScene {
    id: "audio.waveform",
    label: "Waveform",
    categories: &[],
    keywords: &["oscilloscope", "samples", "signal"],
    description: Some(
        "From the oldest sample heard, at 0, to the newest, at 1. Tip: draw it with Bars, or wire it straight into a shape or an image to draw its curve.",
    ),
    interface: waveform_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    hir_node: |_| waveform(),
};

/// The frequency Spectrum's argument 0 reads: the lowest a human hears.
pub const SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ: f64 = 20.0;
/// The frequency Spectrum's argument 1 reads: the highest a human hears.
pub const SPECTRUM_HIGHEST_FREQUENCY_IN_HERTZ: f64 = 20_000.0;

/// Spectrum's output, the level of a frequency.
pub const SPECTRUM_OUTPUT: &str = "spectrum";
/// Waveform's output, a sample of the window heard.
pub const WAVEFORM_OUTPUT: &str = "waveform";

pub fn spectrum_built_in() -> &'static BuiltInScene {
    &SPECTRUM
}

pub fn waveform_built_in() -> &'static BuiltInScene {
    &WAVEFORM
}

/// The frequency Spectrum reads at the argument `position`, on a logarithmic axis: 0 is
/// [`SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ`], 1 [`SPECTRUM_HIGHEST_FREQUENCY_IN_HERTZ`], and past
/// them the same axis goes on.
pub fn spectrum_frequency_in_hertz(position: f64) -> f64 {
    SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ * spectrum_frequency_ratio().powf(position)
}

/// The argument at which Spectrum reads `frequency_in_hertz`: the inverse of
/// [`spectrum_frequency_in_hertz`], minus infinity at 0 Hz.
pub fn spectrum_position(frequency_in_hertz: f64) -> f64 {
    (frequency_in_hertz / SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ).ln() / spectrum_frequency_ratio().ln()
}

fn spectrum_frequency_ratio() -> f64 {
    SPECTRUM_HIGHEST_FREQUENCY_IN_HERTZ / SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ
}

/// How much of the audio an analysis hears: the [`SPECTRUM_MAX_SAMPLE_COUNT`] samples its
/// spectrum reads at most from 41 kHz up; a slower device's spectrum reads fewer.
pub(crate) const AUDIO_WINDOW: Duration = Duration::from_millis(100);

/// The most samples a spectrum is computed over: about 85 ms at 48 kHz, bins about 12 Hz apart,
/// narrow enough for a bass band.
const SPECTRUM_MAX_SAMPLE_COUNT: NonZeroU32 = NonZeroU32::MIN.saturating_add(4095);

/// The input of the level an analysis reads as silence, in dB relative to full scale.
pub(crate) const FLOOR_INPUT: &str = "floor";
/// The input of how fast a level rises.
pub(crate) const ATTACK_INPUT: &str = "attack";
/// The input of how fast a level falls.
pub(crate) const RELEASE_INPUT: &str = "release";

/// The audio role an analysis hears, over [`AUDIO_WINDOW`].
pub(crate) fn heard_audio() -> InheritedRole {
    InheritedRole::Audio {
        history: AUDIO_WINDOW,
    }
}

/// An input smoothing an analysis's levels.
struct SmoothingInput {
    id: &'static str,
    label: &'static str,
    value_type: ValueType,
    encoding: Encoding,
    default: Value,
    editing_spec: EditingSpec,
}

/// The floor, the attack and the release: the floor over the range of a quiet room to full scale,
/// the times multiplied as they are dragged.
fn smoothing_input_table() -> [SmoothingInput; 3] {
    let time = |id, label, seconds| SmoothingInput {
        id,
        label,
        value_type: ValueType::Duration,
        encoding: Encoding::Duration {
            unit: TimeEncodingUnit::Nanoseconds,
        },
        default: Value::Duration(DurationValue::from_seconds_f64(seconds)),
        editing_spec: EditingSpec {
            scale: Scale::Logarithmic {
                drag_log_speed: None,
            },
            ..EditingSpec::default()
        },
    };
    [
        SmoothingInput {
            id: FLOOR_INPUT,
            label: "Floor (dB)",
            value_type: ValueType::Number,
            encoding: Encoding::Number,
            default: Value::Number(NumberValue(-60.0)),
            editing_spec: EditingSpec::of_soft_range(-100.0, 0.0),
        },
        time(ATTACK_INPUT, "Attack", 0.01),
        time(RELEASE_INPUT, "Release", 0.3),
    ]
}

/// The inputs smoothing an analysis's levels, the floor, the attack and the release, each with
/// its default and how it is edited.
pub(crate) fn smoothing_inputs() -> Result<Vec<InputSlot>> {
    (smoothing_input_table().into_iter())
        .map(|input| {
            Ok(InputSlot::new(InputSlotContract::new(
                SlotId::new(input.id)?,
                LeafType::single(input.value_type),
                AcceptedEncodings::only(input.encoding),
            ))
            .with_label(Some(input.label.to_owned()), None)
            .with_default(input.default, input.editing_spec))
        })
        .collect()
}

/// The smoothing inputs as parameters of `graph`, at their defaults: the floor, the attack and the
/// release.
fn smoothing_parameters(
    graph: &mut HirGraph,
) -> (
    OutputPin<DtyNumber>,
    OutputPin<DtyDuration>,
    OutputPin<DtyDuration>,
) {
    let [floor, attack, release] = smoothing_input_table();
    (
        graph.add_parameter_with_default::<DtyNumber>(floor.id, floor.default, floor.editing_spec),
        graph.add_parameter_with_default::<DtyDuration>(
            attack.id,
            attack.default,
            attack.editing_spec,
        ),
        graph.add_parameter_with_default::<DtyDuration>(
            release.id,
            release.default,
            release.editing_spec,
        ),
    )
}

/// The audio `graph` hears over [`AUDIO_WINDOW`], its channels averaged into one column, and its
/// sample rate.
pub(crate) fn downmixed_audio_and_rate(
    graph: &mut HirGraph,
) -> Result<(
    OutputPin<DtyBuffer<DtyNumber>>,
    OutputPin<TypedAtConstruction>,
)> {
    let window = graph.add_node(HirAudioWindow::new(AUDIO_WINDOW).labeled("Audio window"));
    let sample_rate = {
        let mut member =
            HirBundleMember::new(Bundle::from(audio_table()), &audio_sample_rate_id())?;
        member.bundle.connect(window.clone())?;
        graph.add_node(member)
    };
    Ok((downmixed(graph, window)?, sample_rate))
}

/// The audio `graph` hears over [`AUDIO_WINDOW`], its channels averaged into one column.
fn downmixed_audio(graph: &mut HirGraph) -> Result<OutputPin<DtyBuffer<DtyNumber>>> {
    let window = graph.add_node(HirAudioWindow::new(AUDIO_WINDOW).labeled("Audio window"));
    downmixed(graph, window)
}

/// The columns of the audio Table `window` averaged into one.
fn downmixed(
    graph: &mut HirGraph,
    window: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<DtyBuffer<DtyNumber>>> {
    let mut downmix = HirDownmix::new().labeled("Downmix");
    downmix.table.connect(window)?;
    Ok(graph.add_node(downmix))
}

/// The spectrum of `samples`, over at most their last [`SPECTRUM_MAX_SAMPLE_COUNT`].
pub(crate) fn spectrum_of(
    graph: &mut HirGraph,
    samples: OutputPin<DtyBuffer<DtyNumber>>,
) -> OutputPin<DtyBuffer<DtyNumber>> {
    let mut spectrum = HirSpectrum::new(SPECTRUM_MAX_SAMPLE_COUNT).labeled("Spectrum");
    spectrum.samples.connect(samples);
    graph.add_node(spectrum)
}

/// A Table of the one column `column`, read by code as `<input>_<column>(row)`.
fn one_column_table(column: &str) -> Result<Table> {
    Table::new(
        vec![Member {
            id: SlotId::new(column)?,
            slot_type: SlotType::column_of(ValueType::Number),
            role: None,
        }],
        Vec::new(),
    )
}

/// The input of a function reading the audio's sample rate.
const SAMPLE_RATE_INPUT: &str = "sample_rate";

/// A function of a number computing a number, of the code `wgsl` defining `fn main`, reading the
/// Table `input` of the one column `column`, `values` its rows, and the sample rate
/// `sample_rate` if given.
fn function_reading(
    graph: &mut HirGraph,
    wgsl: String,
    input: &str,
    column: &str,
    values: OutputPin<DtyBuffer<DtyNumber>>,
    sample_rate: Option<OutputPin<TypedAtConstruction>>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let table = one_column_table(column)?;
    let rows = {
        let mut rows = HirBundle::new(Bundle::from(table.clone()));
        rows.input_pin(column)?.connect(values)?;
        graph.add_node(rows)
    };
    let computed = function_of_a_number(Encoding::Number);
    let environment = CodeEnvironment::none().computing(computed.encoding, None);
    let inputs = match sample_rate {
        Some(_) => vec![(
            SlotId::new(SAMPLE_RATE_INPUT)?,
            ValueFunctionType {
                encoding: Encoding::Frequency.into(),
                form: Form::Value,
            },
            InputKind::Ordinary,
        )],
        None => Vec::new(),
    };
    let mut function = HirValueFunction::new(wgsl, "main", computed, inputs, environment)?;
    function.add_table(SlotId::new(input)?, RowLayout::of_columns(table)?)?;
    if let Some(sample_rate) = sample_rate {
        function
            .input_pin(SAMPLE_RATE_INPUT)?
            .connect(sample_rate)?;
    }
    function.input_pin(input)?.connect(rows)?;
    Ok(graph.add_node(function))
}

/// The function of a number an audio scene gives, `id`, labelled `label`: a generator's output.
fn function_output(id: &str, label: &str) -> Result<OutputSlot> {
    let function = function_of_a_number(Encoding::Number);
    let contract = OutputSlotContract::of_leaves(
        SlotId::new(id)?,
        ByDimension::Same(LeafOutput::computed_by_code(
            function.leaf_type(),
            Encoding::Number,
        )),
    )
    .with_role(Role::Archetype(ArchetypePart::GeneratorOutput));
    Ok(OutputSlot::new(contract).with_label(Some(label.to_owned()), None))
}

/// The floor, the attack and the release in, and the audio heard; the level of each frequency out,
/// a function of its [`spectrum_position`].
fn spectrum_interface() -> Result<Interface> {
    let mut inputs = smoothing_inputs()?;
    inputs.push(InputSlot::of_inherited_role(heard_audio()));
    Ok(Interface {
        inputs,
        outputs: vec![function_output(SPECTRUM_OUTPUT, "Level of a frequency")?],
    })
}

/// The level of each bin of the spectrum, smoothed from the last step's in a state of its own,
/// read at the frequency [`spectrum_frequency_in_hertz`] of its argument, between bins by a
/// function interpolating them along a logarithmic frequency axis: from 0 at the floor to 1 at
/// full scale, 0 out of the spectrum.
fn spectrum() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (floor, attack, release) = smoothing_parameters(&mut graph);
    let (samples, sample_rate) = downmixed_audio_and_rate(&mut graph)?;
    let amplitudes = spectrum_of(&mut graph, samples);
    // Seeded empty, no level, which the smoothing takes the first levels heard for.
    let state = StateSpec::<DtyBuffer<DtyNumber>>::new(
        StateId::named("smoothed levels"),
        NonZeroUsize::MIN,
        {
            let mut seed = HirGraph::new();
            let empty = seed.add_node(HirEmptyBuffer::new().labeled("No level yet"));
            seed.set_output(empty);
            seed
        },
    );
    let levels = {
        let mut levels = HirSmoothedLevels::new().labeled("Smoothed levels");
        levels.amplitudes.connect(amplitudes);
        levels.previous.connect(state.read(&mut graph, 1));
        levels.floor_in_decibels.connect(floor);
        levels.attack.connect(attack);
        levels.release.connect(release);
        graph.add_node(levels)
    };
    state.write(&mut graph, levels);
    let function = function_reading(
        &mut graph,
        spectrum_wgsl(),
        "levels",
        "level",
        levels,
        Some(sample_rate),
    )?;
    graph.add_output(SPECTRUM_OUTPUT, function);
    Ok(Box::new(graph))
}

/// [`spectrum_frequency_in_hertz`] in WGSL, then the spectrum read at that frequency: bin `k` of
/// `count` is at `k * sample_rate / (2 * (count - 1))` hertz, from DC to Nyquist.
fn spectrum_wgsl() -> String {
    let lowest = SPECTRUM_LOWEST_FREQUENCY_IN_HERTZ;
    let ratio = spectrum_frequency_ratio();
    format!(
        r"
fn main(position: f32) -> f32 {{
    let frequency = {lowest:?} * pow({ratio:?}, position);
    let count = levels_count();
    if count < 2u {{
        return 0.0;
    }}
    let last = count - 1u;
    let bin_width = sample_rate() / f32(2u * last);
    let bin = frequency / bin_width;
    if bin >= f32(last) {{
        return select(0.0, levels_level(last), bin == f32(last));
    }}
    let below = u32(floor(bin));
    let above = below + 1u;
    // Between DC and the first bin no logarithm holds: linear there.
    var fraction = bin - f32(below);
    if below > 0u {{
        fraction = log(bin / f32(below)) / log(f32(above) / f32(below));
    }}
    return mix(levels_level(below), levels_level(above), fraction);
}}
"
    )
}

/// The audio heard; its samples out, a function of where in the window heard, from 0 to 1.
fn waveform_interface() -> Result<Interface> {
    Ok(Interface {
        inputs: vec![InputSlot::of_inherited_role(heard_audio())],
        outputs: vec![function_output(WAVEFORM_OUTPUT, "Sample")?],
    })
}

/// The downmixed window, read by a function between its samples: the oldest at 0, the newest at 1,
/// 0 out of them.
fn waveform() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let samples = downmixed_audio(&mut graph)?;
    let function = function_reading(
        &mut graph,
        WAVEFORM_WGSL.to_owned(),
        "window",
        "sample",
        samples,
        None,
    )?;
    graph.add_output(WAVEFORM_OUTPUT, function);
    Ok(Box::new(graph))
}

const WAVEFORM_WGSL: &str = r"
fn main(position: f32) -> f32 {
    let count = window_count();
    if count == 0u || position < 0.0 || position > 1.0 {
        return 0.0;
    }
    let sample = position * f32(count - 1u);
    let before = u32(floor(sample));
    let after = min(before + 1u, count - 1u);
    return mix(window_sample(before), window_sample(after), sample - f32(before));
}
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spectrum_position_maps_back_to_its_frequency() {
        for position in [-0.5, 0.0, 0.3, 1.0, 1.7] {
            let back = spectrum_position(spectrum_frequency_in_hertz(position));
            assert!(
                (back - position).abs() < 1e-9,
                "{position} came back as {back}"
            );
        }
        assert!(
            (spectrum_frequency_in_hertz(1.0) - SPECTRUM_HIGHEST_FREQUENCY_IN_HERTZ).abs() < 1e-6
        );
    }

    /// Spectrum's description says 1 kHz is at about 0.57 and each octave 0.1 further.
    #[test]
    fn the_spectrum_description_s_numbers_hold() {
        assert!((spectrum_position(1000.0) - 0.57).abs() < 0.005);
        assert!((spectrum_position(2000.0) - spectrum_position(1000.0) - 0.1).abs() < 0.005);
    }
}
