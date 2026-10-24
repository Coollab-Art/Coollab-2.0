//! Turns `isf.meta.INPUTS` and `isf.meta.IMPORTED` into graph-desc nodes and
//! ShaderCodeBuilder declarations.

use super::compile::{SHARED_BIND_GROUP, ShaderCodeBuilder, SharedImageEntry};
use super::parse as isf;
use crate::convert::convert_to_if_needed;
use crate::data_graph::*;
use crate::glsl::ubo_encoding;
use crate::image::DtnLoadImage;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::*;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use utils::{Result, ResultExt, contains_keyword, internal_error, user_error};
use values::prelude::*;
use variables::prelude::*;

/// Emits only the built-ins the shader actually references (TIME, TIMEDELTA, FRAMEINDEX,
/// DATE), to avoid unnecessary cache invalidation: TIME changes every frame, so a shader
/// that doesn't reference it shouldn't re-render every frame.
///
/// TIMEDELTA, DATE, FRAMEINDEX and IMG_SIZE were introduced in the ISF v2 spec, but the official
/// implementation (VVISFKit) defines them for v1 too - so we do the same. See `20-ISF Versions.md`.
pub(super) fn add_builtin_isf_uniforms(
    combined_code: &str,
    isf_name: &str,
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut UniformProducers,
    graph_desc: &mut IrGraph,
) -> Result<()> {
    // Comments have already been stripped, so any keyword we see is genuinely used by the shader.
    // TODO(ISF) by-name match, not scope-aware: a user variable named TIME/FRAMEINDEX/DATE
    // would spuriously emit the builtin uniform. Fixing needs AST scope analysis (a naive
    // AST identifier scan has the same false positive); doesn't occur in real ISF shaders.
    // See `79-GLSL AST.md`.
    let uses_time = contains_keyword(combined_code, "TIME");
    let uses_timedelta = contains_keyword(combined_code, "TIMEDELTA");
    if uses_time || uses_timedelta {
        let time_var_id = VariableId::stable("Time", isf_name, "TIME");
        let time = graph_desc.add_node(DtnVariable::<DtyTime>::new(
            time_var_id,
            NamedVariable {
                name: "Time".to_owned(),
                value: ValueWithMetadata::Time(TimeValue::ZERO, TimeMetadata::default()),
            },
        ));
        if uses_timedelta {
            let mut convert =
                DtnConvertTimeToFloat::new(TimeComponent::DeltaTime, TimeUnit::Seconds);
            convert.time.connect(time);
            let producer = graph_desc.add_node(convert);
            add_builtin_uniform(
                code_builder,
                uniforms,
                ShaderType::Float,
                "TIMEDELTA",
                producer,
                graph_desc,
            )?;
        }
        if uses_time {
            let mut convert = DtnConvertTimeToFloat::new(TimeComponent::Time, TimeUnit::Seconds);
            convert.time.connect(time);
            let producer = graph_desc.add_node(convert);
            add_builtin_uniform(
                code_builder,
                uniforms,
                ShaderType::Float,
                "TIME",
                producer,
                graph_desc,
            )?;
        }
    }

    if contains_keyword(combined_code, "FRAMEINDEX") {
        let frame_index_var_id = VariableId::stable("FrameIndex", isf_name, "FRAMEINDEX");
        let producer = graph_desc.add_node(DtnVariable::<DtyFrameIndex>::new(
            frame_index_var_id,
            NamedVariable {
                name: "Frame Index".to_owned(),
                value: ValueWithMetadata::FrameIndex(
                    FrameIndexValue::ZERO,
                    FrameIndexMetadata::default(),
                ),
            },
        ));
        add_builtin_uniform(
            code_builder,
            uniforms,
            ShaderType::Int,
            "FRAMEINDEX",
            producer,
            graph_desc,
        )?;
    }

    if contains_keyword(combined_code, "DATE") {
        let producer = graph_desc.add_node(DtnVariable::<DtyDate>::new_ambient(VariableId(
            "/Exposed/date".to_owned(),
        )));
        add_builtin_uniform(
            code_builder,
            uniforms,
            ShaderType::Vec4,
            "DATE",
            producer,
            graph_desc,
        )?;
    }
    Ok(())
}

/// Declares the UBO field (in the shader source) and records the producer that
/// feeds it. A producer whose authoring type isn't the one `shader_type` is fed
/// by gets an explicit `DtnConvertTo` inserted here (e.g. a `FrameIndex`
/// feeding an `int`).
fn add_builtin_uniform(
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut UniformProducers,
    shader_type: ShaderType,
    isf_name: &str,
    producer: impl IntoOutputPin,
    graph: &mut IrGraph,
) -> Result<()> {
    code_builder.add_ubo_fields(&format!("{shader_type} {isf_name};\n"));
    let producer = convert_to_if_needed(graph, producer, shader_type.authoring_data_type())?;
    uniforms.push((isf_name.to_owned(), producer));
    Ok(())
}

pub(super) fn add_isf_variable_inputs(
    isf: &isf::Isf,
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut UniformProducers,
    graph_desc: &mut IrGraph,
) -> Result<HashMap<String, OutputPin<TypedAtConstruction>>> {
    let mut name_in_code_to_producer = HashMap::<String, OutputPin<TypedAtConstruction>>::new();
    for input in isf.meta.INPUTS.iter() {
        if !matches!(
            input.metadata,
            isf::Metadata::Image {} | isf::Metadata::Audio { .. } | isf::Metadata::AudioFFT { .. }
        ) {
            let producer = producer_of_input(input_producers, &input.NAME)?;
            let name_in_code =
                add_value_input(code_builder, input, producer, uniforms, graph_desc)?;
            name_in_code_to_producer.insert(name_in_code, producer);
        }
    }
    Ok(name_in_code_to_producer)
}

/// Every ISF image input is one of the node's pins, whose producer feeds the
/// shared bind group directly. Composition roles (Modifier's `inputImage`,
/// Transition's `startImage`/`endImage`) are derived from the pin names by the
/// linker.
pub(super) fn add_isf_image_inputs(
    isf: &isf::Isf,
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<SharedImageEntry>,
) -> Result<()> {
    for input in isf.meta.INPUTS.iter() {
        if matches!(input.metadata, isf::Metadata::Image {}) {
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

/// The producer connected to the node's pin for this ISF input. The pins are
/// built from the same INPUTS list, so a miss means an unplugged pin.
fn producer_of_input(
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    name: &str,
) -> Result<OutputPin<TypedAtConstruction>> {
    input_producers.get(name).copied().ok_or_else(|| {
        internal_error!("the '{name}' input pin is unplugged - connect it before expand_into")
    })
}

/// Each audio input gets its own AudioCapture node (+ FFT node for audioFFT). They bind as
/// textures just like image inputs. See `56-ISF Audio.md`.
pub(super) fn add_isf_audio_inputs(
    isf: &isf::Isf,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<SharedImageEntry>,
    graph_desc: &mut IrGraph,
) -> Result<()> {
    for input in isf.meta.INPUTS.iter() {
        let (kind, max) = match &input.metadata {
            isf::Metadata::Audio { MAX } => {
                let max = MAX.map(|m| m as u32);
                // MAX=1 means "give me the volume" - see `61-Volume Node and FloatNumber.md`
                let kind = if max == Some(1) {
                    AudioNodeKind::Volume
                } else {
                    AudioNodeKind::Waveform
                };
                (kind, max)
            }
            isf::Metadata::AudioFFT { MAX } => (AudioNodeKind::Fft, MAX.map(|m| m as u32)),
            _ => continue,
        };
        add_audio_node(
            code_builder,
            &input.NAME,
            max,
            kind,
            shared_image_entries,
            graph_desc,
        )?;
    }
    Ok(())
}

pub(super) fn add_imported_images(
    isf: &isf::Isf,
    path_to_folder_containing_node: &Path,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<SharedImageEntry>,
    graph_desc: &mut IrGraph,
) -> Result<()> {
    let Some(imported) = &isf.meta.IMPORTED else {
        return Ok(());
    };
    for kv in imported {
        // TODO(ISF) display error to isf dev if "path" is an absolute path
        // TODO(Web) the node's sibling files come from wherever a browser build
        // gets the node library from, not from disk.
        #[allow(clippy::disallowed_methods)]
        let abs_path = path_to_folder_containing_node
            .join(Path::new(&kv.1.PATH))
            .canonicalize()
            .with_context(|| {
                format!(
                    "IMPORTED image '{}': file '{}' not found relative to '{}'",
                    kv.0,
                    kv.1.PATH,
                    path_to_folder_containing_node.display()
                )
            })?;
        add_image_node(
            code_builder,
            kv.0,
            format!("IMPORTED image '{}'", kv.0),
            abs_path,
            shared_image_entries,
            graph_desc,
        )?;
    }
    Ok(())
}

/// Uses 1:1 UV sampling (`add_texture_2d`); see `73-IMPORTED Image Sampling.md`.
fn add_image_node(
    code_builder: &mut ShaderCodeBuilder,
    name: &str,
    label: String,
    path: std::path::PathBuf,
    entries: &mut Vec<SharedImageEntry>,
    graph: &mut IrGraph,
) -> Result<()> {
    let path_source = graph.add_node(DtnConstant::new(PathValue::new(path)));
    // TODO(ISF) is_hot_reloaded should be true? Or configurable? Or hot reloaded if in isf dev mode?
    let mut load_image = DtnLoadImage::new();
    load_image.label = Some(label);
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

    let audio = match kind {
        AudioNodeKind::Fft => {
            // For FFT: AudioInput passes through the full input window (no downsampling).
            // FFT operates on single-channel Buffer, so it's wrapped in PerChannel to handle
            // multi-channel audio automatically.
            let capture = add_audio_input(graph, name, default_input_duration, None);
            add_per_channel(
                graph,
                capture,
                DtnFft::new(output_sample_count).labeled(format!("FFT for '{name}'")),
                |node| &mut node.audio,
            )
        }
        AudioNodeKind::Volume => {
            // Use PerChannel(AudioVolume) to compute RMS on each channel, producing a
            // 1-pixel-wide texture with one row per channel.
            let capture = add_audio_input(graph, name, default_input_duration, None);
            add_per_channel(
                graph,
                capture,
                DtnAudioVolume::new().labeled(format!("Audio Volume for '{name}'")),
                |node| &mut node.audio,
            )
        }
        AudioNodeKind::Waveform => add_audio_input(
            graph,
            name,
            default_input_duration,
            Some(output_sample_count),
        ),
    };

    // Audio nodes produce a MultiChannelBuffer; wrap it in a ToImage node so it
    // binds as a real Image (type-honest - see `111-Audio as Image Node.md`).
    let mut to_image = DtnMultiChannelBufferToImage {
        label: Some(format!("Audio texture for '{name}'")),
        ..Default::default()
    };
    to_image.buffer.connect(audio);
    entries.push(SharedImageEntry {
        name: name.to_owned(),
        producer: graph.add_node(to_image),
    });
    match kind {
        AudioNodeKind::Fft | AudioNodeKind::Volume => {
            // FFT and volume values are already in 0..1 range, no centering needed.
            code_builder.add_texture_2d_audio_raw(name, SHARED_BIND_GROUP);
        }
        AudioNodeKind::Waveform => {
            // Raw waveform oscillates between -1 and 1, center around 0.5.
            code_builder.add_texture_2d_audio_waveform(name, SHARED_BIND_GROUP);
        }
    }
    Ok(())
}

fn add_audio_input(
    graph: &mut IrGraph,
    name: &str,
    input_duration: Duration,
    output_sample_count: Option<u32>,
) -> OutputPin<DtyMultiChannelBuffer> {
    graph.add_node(DtnAudioInput {
        label: Some(format!("Audio input for '{name}'")),
        input_duration,
        output_sample_count,
    })
}

/// Wraps `inner` in a PerChannel decorator fed by `capture`. The decorator's
/// body is a compilation unit with the signature PerChannel requires - one
/// Buffer parameter (the channel, fed per iteration) and one Buffer out - so
/// `inner` goes into a `DataGraph` whose input pin feeds the pin
/// `audio_pin_of` picks out. See `85-IrGraph and OpList.md`.
fn add_per_channel<N>(
    graph: &mut IrGraph,
    capture: OutputPin<DtyMultiChannelBuffer>,
    mut inner: N,
    audio_pin_of: impl FnOnce(&mut N) -> &mut InputPin<DtyBuffer>,
) -> OutputPin<DtyMultiChannelBuffer>
where
    N: TypedDataNode<Outputs = OutputPin<DtyBuffer>> + Clone + 'static,
{
    let label = inner.label().map(str::to_owned);
    let mut body = DataGraph::new();
    let channel = body.add_input::<DtyBuffer>("channel");
    audio_pin_of(&mut inner).connect(channel);
    let output = body.add_node(inner);
    body.set_output(output);

    let mut per_channel = DtnPerChannel::new(body);
    per_channel.label = label;
    per_channel.audio.connect(capture);
    graph.add_node(per_channel)
}

/// Declares the shader-side UBO field for one non-image ISF input and records
/// the producer feeding it - the node's pin producer, bridged through an
/// explicit `DtnConvertTo` to the authoring type its shader type is fed by
/// (e.g. Bool -> Int, Color -> Vec4). Returns the name the shader code (and render-size
/// expressions) reads the input as. See `133-ISF Inputs as Boundary Ports.md`.
fn add_value_input(
    code_builder: &mut ShaderCodeBuilder,
    input: &isf::VariableBlueprint,
    producer: OutputPin<TypedAtConstruction>,
    uniforms: &mut UniformProducers,
    graph: &mut IrGraph,
) -> Result<String> {
    let metadata = value_metadata_from_isf_metadata(&input.metadata)
        .with_context(|| format!("input '{}'", input.NAME))?;
    let default_value = metadata.default_value();
    let value_ref = ValueRef::from(&default_value);

    // See `40-Bool Input Global Variable.md`
    let encoding = ubo_encoding(&value_ref).with_context(|| format!("input '{}'", input.NAME))?;
    let ubo_field_name = match encoding.logical_override {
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
    code_builder.add_ubo_fields(format!("{} {ubo_field_name};\n", encoding.stored_as).as_str());

    // Recorded under the UBO *field* name it fills (`_coollab_ubo_{NAME}` for
    // overridden types like bool), not the ISF input NAME.
    let field_producer =
        convert_to_if_needed(graph, producer, encoding.stored_as.authoring_data_type())?;
    uniforms.push((ubo_field_name, field_producer));

    Ok(input.NAME.clone())
}

/// The pin an ISF input declares on the node: named after the input, typed by
/// its logical data type, carrying the label + metadata (range, default,
/// options) from the ISF JSON. Image inputs get a plain `Image` pin; audio
/// inputs get none (they become capture nodes, not pins).
pub(super) fn input_pin_of_isf_input(
    input: &isf::VariableBlueprint,
) -> Result<Option<InputPin<TypedAtConstruction>>> {
    Ok(match &input.metadata {
        isf::Metadata::Image {} => Some(InputPin::new_typed(input.NAME.clone(), DataType::Image)),
        isf::Metadata::Audio { .. } | isf::Metadata::AudioFFT { .. } => None,
        _ => {
            let display_name = input.LABEL.as_ref().unwrap_or(&input.NAME).clone();
            let metadata = value_metadata_from_isf_metadata(&input.metadata)
                .with_context(|| format!("input '{}'", input.NAME))?;
            let data_type = DataType::of_value(&metadata.default_value());
            Some(
                InputPin::new_typed(&input.NAME, data_type)
                    .with_label(display_name)
                    .with_metadata(metadata),
            )
        }
    })
}

/// Errors on a malformed `long` (no VALUES, or VALUES/LABELS lengths disagree).
/// Image/audio variants are handled as texture nodes elsewhere and must not reach
/// here (the caller filters them out).
fn value_metadata_from_isf_metadata(meta: &isf::Metadata) -> Result<ValueMetadata> {
    Ok(match meta {
        isf::Metadata::Float {
            DEFAULT,
            IDENTITY,
            MIN,
            MAX,
        } => ValueMetadata::Float(FloatMetadata {
            default: DEFAULT.unwrap_or(FloatMetadata::default().default),
            identity: *IDENTITY,
            min: *MIN,
            max: *MAX,
            ..Default::default()
        }),
        isf::Metadata::Bool { DEFAULT, IDENTITY } => ValueMetadata::Bool(BoolMetadata {
            default: DEFAULT.unwrap_or(BoolMetadata::default().default),
            identity: *IDENTITY,
        }),
        isf::Metadata::Event {} => ValueMetadata::Event(EventMetadata {}),
        isf::Metadata::Long {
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
        isf::Metadata::Color { DEFAULT, IDENTITY } => ValueMetadata::Color(ColorMetadata {
            default: DEFAULT
                .map(|arr| {
                    ColorValue::new(arr[0] as f32, arr[1] as f32, arr[2] as f32, arr[3] as f32)
                })
                .unwrap_or(ColorMetadata::default().default),
            identity: IDENTITY.map(|arr| {
                ColorValue::new(arr[0] as f32, arr[1] as f32, arr[2] as f32, arr[3] as f32)
            }),
        }),
        isf::Metadata::Point2D {
            DEFAULT,
            IDENTITY,
            MIN,
            MAX,
        } => ValueMetadata::Vec2(Vec2Metadata {
            default: DEFAULT
                .map(|arr| glam::DVec2::new(arr[0], arr[1]))
                .unwrap_or(Vec2Metadata::default().default),
            identity: IDENTITY.map(|arr| glam::DVec2::new(arr[0], arr[1])),
            min: MIN.map(|arr| glam::DVec2::new(arr[0], arr[1])),
            max: MAX.map(|arr| glam::DVec2::new(arr[0], arr[1])),
        }),
        isf::Metadata::Image {} | isf::Metadata::Audio { .. } | isf::Metadata::AudioFFT { .. } => {
            // Handled as texture nodes, not value input ports - the caller filters
            // these out before calling here.
            return Err(internal_error!(
                "value_metadata_from_isf_metadata called with an image/audio input"
            ));
        }
    })
}
