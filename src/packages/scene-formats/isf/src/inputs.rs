//! Turns `isf.header.INPUTS` and `isf.header.IMPORTED` into IR nodes and
//! the declarations of the shared UBO and the ShaderCodeBuilder.

use super::compile::{SHARED_BIND_GROUP, SharedImageEntry};
use super::interface::value_encoding;
use super::parse as isf;
use super::shader_code::{AudioRange, ShaderCodeBuilder};
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use compiler::pin::*;
use compiler::table::DtnForEachColumn;
use compiler::{BuiltinUniform, GlslUniformBlock};
use glsl_utils::logical_override;
use runtime::operations::prelude::*;
use scene_format::FileOnDisk;
use slots::prelude::*;
use slots::{ChannelRole, Encoding, IntWidth};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};

/// The builtins an ISF reads, by their ISF names. TIMEDELTA, DATE, FRAMEINDEX
/// and IMG_SIZE were introduced in the ISF v2 spec, but the official
/// implementation (VVISFKit) defines them for v1 too - so we do the same. See
/// `20-ISF Versions.md`.
pub(super) const ISF_BUILTINS: &[(BuiltinUniform, &str)] = &[
    (BuiltinUniform::Time, "TIME"),
    (BuiltinUniform::TimeDelta, "TIMEDELTA"),
    (BuiltinUniform::FrameIndex, "FRAMEINDEX"),
    (BuiltinUniform::Date, "DATE"),
];

pub(super) fn add_isf_variable_inputs(
    isf: &isf::ParsedIsf,
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    code_builder: &mut ShaderCodeBuilder,
    uniform_block: &mut GlslUniformBlock,
    graph: &mut IrGraph,
) -> Result<()> {
    for input in isf.header.INPUTS.iter() {
        if !matches!(
            input.input_type,
            isf::InputType::Image {}
                | isf::InputType::Audio { .. }
                | isf::InputType::AudioFFT { .. }
        ) {
            let producer = producer_of_input(input_producers, &input.NAME)?;
            add_value_input(code_builder, input, producer, uniform_block, graph)?;
        }
    }
    Ok(())
}

/// Every ISF image input is one of the scene's interface inputs, whose producer
/// every pass binds directly, in the shared group.
pub(super) fn add_isf_image_inputs(
    isf: &isf::ParsedIsf,
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<SharedImageEntry>,
) -> Result<()> {
    for input in isf.header.INPUTS.iter() {
        if matches!(input.input_type, isf::InputType::Image {}) {
            let producer = producer_of_input(input_producers, &input.NAME)?;
            shared_image_entries.push(SharedImageEntry {
                name: input.NAME.clone(),
                producer: producer.try_typed::<DtyImage>()?,
            });
            code_builder.add_texture_2d(&input.NAME, SHARED_BIND_GROUP);
        }
    }
    Ok(())
}

/// The producer of the ISF input `name`. The interface is built from the same
/// INPUTS, so a miss is our bug.
fn producer_of_input(
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    name: &str,
) -> Result<OutputPin<TypedAtConstruction>> {
    input_producers
        .get(name)
        .cloned()
        .with_internal_context(|| {
            format!("no producer for the ISF input '{name}': the interface and INPUTS disagree")
        })
}

/// Each audio input gets its own audio input node, then an FFT per channel
/// for audioFFT, or a volume per channel for a MAX of 1. They bind as
/// textures just like image inputs. See `56-ISF Audio.md`.
pub(super) fn add_isf_audio_inputs(
    isf: &isf::ParsedIsf,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<SharedImageEntry>,
    graph: &mut IrGraph,
) -> Result<()> {
    for input in isf.header.INPUTS.iter() {
        let (kind, max) = match &input.input_type {
            isf::InputType::Audio { MAX } => {
                let max = MAX.map(|max| max as u32);
                // MAX=1 means "give me the volume" - see `61-Volume Node and FloatNumber.md`
                let kind = if max == Some(1) {
                    AudioNodeKind::Volume
                } else {
                    AudioNodeKind::Waveform
                };
                (kind, max)
            }
            isf::InputType::AudioFFT { MAX } => (AudioNodeKind::Fft, MAX.map(|max| max as u32)),
            _ => continue,
        };
        add_audio_node(
            code_builder,
            &input.NAME,
            max,
            kind,
            shared_image_entries,
            graph,
        )?;
    }
    Ok(())
}

pub(super) fn add_imported_images(
    isf: &isf::ParsedIsf,
    files: &BTreeMap<String, FileOnDisk>,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<SharedImageEntry>,
    graph: &mut IrGraph,
) -> Result<()> {
    let Some(imported) = &isf.header.IMPORTED else {
        return Ok(());
    };
    for (name, image) in imported {
        // Every file `read_beside` or a project's copy found: one missing is
        // ours to have dropped.
        let file = files.get(&image.PATH).with_internal_context(|| {
            format!(
                "IMPORTED image '{name}': no file was given for '{}'",
                image.PATH
            )
        })?;
        add_image_node(
            code_builder,
            name,
            format!("IMPORTED image '{name}'"),
            file,
            shared_image_entries,
            graph,
        )?;
    }
    Ok(())
}

/// Uses 1:1 UV sampling (`add_texture_2d`); see `73-IMPORTED Image Sampling.md`.
fn add_image_node(
    code_builder: &mut ShaderCodeBuilder,
    name: &str,
    label: String,
    file: &FileOnDisk,
    entries: &mut Vec<SharedImageEntry>,
    graph: &mut IrGraph,
) -> Result<()> {
    let path_source = graph.add_node(DtnConstant::new(PathValue::new(file.path.clone())));
    // TODO(ISF) is_hot_reloaded should be true? Or configurable? Or hot reloaded if in isf dev mode?
    let mut load_image = DtnLoadImage::new();
    load_image.label = Some(label);
    load_image.content_hash = file.content_hash;
    load_image.path.connect(path_source);
    let node = graph.add_node(load_image)?;
    entries.push(SharedImageEntry {
        name: name.to_owned(),
        producer: node,
    });

    code_builder.add_texture_2d(name, SHARED_BIND_GROUP);
    Ok(())
}

#[derive(Clone, Copy)]
enum AudioNodeKind {
    Fft,
    Volume,
    Waveform,
}

fn add_audio_node(
    code_builder: &mut ShaderCodeBuilder,
    name: &str,
    output_sample_count: Option<u32>,
    kind: AudioNodeKind,
    entries: &mut Vec<SharedImageEntry>,
    graph: &mut IrGraph,
) -> Result<()> {
    let default_input_duration = Duration::from_millis(100);
    let output_sample_count = output_sample_count.unwrap_or(256);
    // TODO(Audio) the device's own layout, which a device change would
    // recompile with: the device opens once a simulation leases it, after
    // compiling. A mono device feeds both columns (`OpAudioInput`), which
    // samples as the one row the ISF reference gives it.
    let channels = vec![ChannelRole::Left, ChannelRole::Right];

    let audio = match kind {
        // The FFT reads the full input window (no downsampling), and runs on
        // each channel.
        AudioNodeKind::Fft => {
            let capture = add_audio_input(graph, name, channels, default_input_duration, None)?;
            for_each_column(
                graph,
                capture,
                DtnFft::new(output_sample_count).labeled(format!("FFT for '{name}'")),
            )?
        }
        // The RMS of each channel: a 1-pixel-wide texture, one row per
        // channel.
        AudioNodeKind::Volume => {
            let capture = add_audio_input(graph, name, channels, default_input_duration, None)?;
            for_each_column(
                graph,
                capture,
                DtnAudioVolume::new().labeled(format!("Audio Volume for '{name}'")),
            )?
        }
        AudioNodeKind::Waveform => add_audio_input(
            graph,
            name,
            channels,
            default_input_duration,
            Some(output_sample_count),
        )?,
    };

    // Audio nodes produce channel columns; a ToImage node makes them a real
    // Image (type-honest - see `111-Audio as Image Node.md`).
    let mut to_image = DtnColumnsToImage::of_channels(&audio.data_type())?;
    to_image.label = Some(format!("Audio texture for '{name}'"));
    to_image.columns.connect(audio)?;
    entries.push(SharedImageEntry {
        name: name.to_owned(),
        producer: graph.add_node(to_image),
    });
    let range = match kind {
        AudioNodeKind::Fft | AudioNodeKind::Volume => AudioRange::ZeroToOne,
        AudioNodeKind::Waveform => AudioRange::MinusOneToOne,
    };
    code_builder.add_texture_2d_audio(name, SHARED_BIND_GROUP, range);
    Ok(())
}

fn add_audio_input(
    graph: &mut IrGraph,
    name: &str,
    channels: Vec<ChannelRole>,
    input_duration: Duration,
    output_sample_count: Option<u32>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut capture = DtnAudioInput::new(channels, input_duration, output_sample_count)?;
    capture.label = Some(format!("Audio input for '{name}'"));
    Ok(graph.add_node(capture))
}

/// `body` run on each channel of the Table `capture` outputs.
fn for_each_column(
    graph: &mut IrGraph,
    capture: OutputPin<TypedAtConstruction>,
    body: impl ErasedDataNode + 'static,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut per_column = DtnForEachColumn::new(&capture.data_type(), body)?;
    per_column.table.connect(capture)?;
    graph.add_node(per_column)
}

/// Declares the shader-side UBO field for one non-image ISF input, holding what
/// its slot accepts, and records the producer feeding it, an enum through an
/// explicit `DtnConvertTo` to the `int` that holds it.
/// See `133-ISF Inputs as Boundary Ports.md`.
fn add_value_input(
    code_builder: &mut ShaderCodeBuilder,
    input: &isf::VariableBlueprint,
    producer: OutputPin<TypedAtConstruction>,
    uniform_block: &mut GlslUniformBlock,
    graph: &mut IrGraph,
) -> Result<()> {
    let encoding = match value_encoding(&input.input_type)
        .with_context(|| format!("input '{}'", input.NAME))?
    {
        Encoding::Enum => Encoding::Integer(IntWidth::I32),
        encoding => encoding,
    };
    // See `40-Bool Input Global Variable.md`
    let ubo_field_name = match logical_override(&encoding) {
        Some((logical_glsl_type, conversion_code)) => {
            let prefixed = format!("_coollab_ubo_{}", input.NAME);
            let converted = conversion_code.replace("{name}", &prefixed);
            code_builder.ubo_type_conversions += &format!(
                "{logical_glsl_type} {name} = {converted};\n",
                name = input.NAME
            );
            prefixed
        }
        None => input.NAME.clone(),
    };
    // Recorded under the UBO *field* name it fills (`_coollab_ubo_{NAME}` for
    // overridden types like bool), not the ISF input NAME.
    uniform_block.add_field(graph, encoding, &ubo_field_name, producer, None)
}

/// Errors on a malformed `long` (no VALUES, or VALUES/LABELS lengths disagree).
/// Image/audio variants are handled as texture nodes elsewhere and must not reach
/// here (the caller filters them out).
pub(super) fn value_metadata_of_input_type(input_type: &isf::InputType) -> Result<ValueMetadata> {
    let color = |[r, g, b, a]: [f64; 4]| ColorValue::new(r as f32, g as f32, b as f32, a as f32);
    Ok(match input_type {
        isf::InputType::Float {
            DEFAULT,
            IDENTITY,
            MIN,
            MAX,
        } => ValueMetadata::Number(NumberMetadata {
            default: DEFAULT.unwrap_or(NumberMetadata::default().default),
            identity: *IDENTITY,
            min: *MIN,
            max: *MAX,
            ..Default::default()
        }),
        isf::InputType::Bool { DEFAULT, IDENTITY } => ValueMetadata::Bool(BoolMetadata {
            default: DEFAULT.unwrap_or(BoolMetadata::default().default),
            identity: *IDENTITY,
        }),
        isf::InputType::Event {} => ValueMetadata::Event(EventMetadata {}),
        isf::InputType::Long {
            DEFAULT,
            IDENTITY,
            VALUES,
            LABELS,
        } => {
            if VALUES.len() != LABELS.len() {
                return Err(user_error!(
                    "a 'long' input has {} VALUES but {} LABELS",
                    VALUES.len(),
                    LABELS.len()
                )
                .fix("give it exactly one LABEL per VALUE, in the same order"));
            }
            if VALUES.is_empty() {
                return Err(user_error!("a 'long' input lists no VALUES")
                    .fix("list its choices in VALUES, with one LABEL each in LABELS"));
            }
            let options: Vec<EnumOption> = VALUES
                .iter()
                .zip(LABELS.iter())
                .map(|(value, label)| EnumOption {
                    as_int: *value,
                    as_string: label.clone(),
                })
                .collect();
            // ISF DEFAULT/IDENTITY are option *values* (as_int), not positions. See `86-Enum Value Model.md`.
            let default = match DEFAULT {
                Some(as_int) => EnumValue::from_int(*as_int, &options),
                None => EnumValue::from_option(&options[0]), // VALUES is non-empty (checked above)
            };
            let identity = IDENTITY.map(|as_int| EnumValue::from_int(as_int, &options));
            ValueMetadata::Enum(EnumMetadata {
                default,
                identity,
                options,
            })
        }
        isf::InputType::Color { DEFAULT, IDENTITY } => ValueMetadata::Color(ColorMetadata {
            default: DEFAULT
                .map(color)
                .unwrap_or(ColorMetadata::default().default),
            identity: IDENTITY.map(color),
        }),
        isf::InputType::Point2D {
            DEFAULT,
            IDENTITY,
            MIN,
            MAX,
        } => ValueMetadata::Vector2(Vector2Metadata {
            default: DEFAULT
                .map(glam::DVec2::from)
                .unwrap_or(Vector2Metadata::default().default),
            identity: IDENTITY.map(glam::DVec2::from),
            min: MIN.map(glam::DVec2::from),
            max: MAX.map(glam::DVec2::from),
        }),
        isf::InputType::Image {}
        | isf::InputType::Audio { .. }
        | isf::InputType::AudioFFT { .. } => {
            // Handled as texture nodes, not value input ports - the caller filters
            // these out before calling here.
            return Err(internal_error!(
                "value_metadata_of_input_type called with an image/audio input"
            ));
        }
    })
}
