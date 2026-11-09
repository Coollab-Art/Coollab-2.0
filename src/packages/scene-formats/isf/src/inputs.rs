//! Turns `isf.header.INPUTS` and `isf.header.IMPORTED` into IR nodes and
//! ShaderCodeBuilder declarations.

use super::compile::{SHARED_BIND_GROUP, ShaderCodeBuilder, SharedImageEntry};
use super::parse as isf;
use compiler::convert_to_if_needed;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use compiler::pin::*;
use glsl_utils::ubo_encoding;
use runtime::DATE_ID;
use runtime::operations::prelude::*;
use scene_format::FileOnDisk;
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;
use utils::{OptionExt, Result, ResultExt, contains_keyword, internal_error, user_error};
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
    id_scope: &str,
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut UniformProducers,
    graph: &mut IrGraph,
) -> Result<()> {
    // Comments have already been stripped, so any keyword we see is genuinely used by the shader.
    // TODO(ISF) by-name match, not scope-aware: a user variable named TIME/FRAMEINDEX/DATE
    // would spuriously emit the builtin uniform. Fixing needs AST scope analysis (a naive
    // AST identifier scan has the same false positive); doesn't occur in real ISF shaders.
    // See `79-GLSL AST.md`.
    let uses_time = contains_keyword(combined_code, "TIME");
    let uses_timedelta = contains_keyword(combined_code, "TIMEDELTA");
    if uses_time || uses_timedelta {
        let time_variable_id = VariableId::stable("Time", id_scope, "TIME");
        let time = graph.add_node(DtnVariable::<DtyTime>::new(
            time_variable_id,
            NamedVariable {
                name: "Time".to_owned(),
                value: ValueWithMetadata::Time(TimeValue::ZERO, TimeMetadata::default()),
            },
        ));
        if uses_timedelta {
            let mut convert =
                DtnConvertTimeToFloat::new(TimeComponent::DeltaTime, TimeUnit::Seconds);
            convert.time.connect(time);
            let producer = graph.add_node(convert);
            add_builtin_uniform(
                code_builder,
                uniforms,
                ShaderType::Float,
                "TIMEDELTA",
                producer,
                graph,
            )?;
        }
        if uses_time {
            let mut convert = DtnConvertTimeToFloat::new(TimeComponent::Time, TimeUnit::Seconds);
            convert.time.connect(time);
            let producer = graph.add_node(convert);
            add_builtin_uniform(
                code_builder,
                uniforms,
                ShaderType::Float,
                "TIME",
                producer,
                graph,
            )?;
        }
    }

    if contains_keyword(combined_code, "FRAMEINDEX") {
        let frame_index_variable_id = VariableId::stable("FrameIndex", id_scope, "FRAMEINDEX");
        let producer = graph.add_node(DtnVariable::<DtyFrameIndex>::new(
            frame_index_variable_id,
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
            graph,
        )?;
    }

    if contains_keyword(combined_code, "DATE") {
        let producer = graph.add_node(DtnVariable::<DtyDate>::new_ambient(VariableId(
            DATE_ID.to_owned(),
        )));
        add_builtin_uniform(
            code_builder,
            uniforms,
            ShaderType::Vec4,
            "DATE",
            producer,
            graph,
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
    isf: &isf::ParsedIsf,
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut UniformProducers,
    graph: &mut IrGraph,
) -> Result<HashMap<String, OutputPin<TypedAtConstruction>>> {
    let mut name_in_code_to_producer = HashMap::<String, OutputPin<TypedAtConstruction>>::new();
    for input in isf.header.INPUTS.iter() {
        if !matches!(
            input.input_type,
            isf::InputType::Image {}
                | isf::InputType::Audio { .. }
                | isf::InputType::AudioFFT { .. }
        ) {
            let producer = producer_of_input(input_producers, &input.NAME)?;
            add_value_input(code_builder, input, producer.clone(), uniforms, graph)?;
            name_in_code_to_producer.insert(input.NAME.clone(), producer);
        }
    }
    Ok(name_in_code_to_producer)
}

/// Every ISF image input is one of the scene's signature inputs, whose producer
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

/// The producer of the ISF input `name`. The signature is built from the same
/// INPUTS, so a miss is our bug.
fn producer_of_input(
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    name: &str,
) -> Result<OutputPin<TypedAtConstruction>> {
    input_producers.get(name).cloned().ok_or_else(|| {
        internal_error!("no producer for the ISF input '{name}': the signature and INPUTS disagree")
    })
}

/// Each audio input gets its own AudioCapture node (+ FFT node for audioFFT). They bind as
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
/// the producer feeding it, bridged through an explicit `DtnConvertTo` to the
/// authoring type its shader type is fed by (e.g. Bool -> Int, Color -> Vec4).
/// See `133-ISF Inputs as Boundary Ports.md`.
fn add_value_input(
    code_builder: &mut ShaderCodeBuilder,
    input: &isf::VariableBlueprint,
    producer: OutputPin<TypedAtConstruction>,
    uniforms: &mut UniformProducers,
    graph: &mut IrGraph,
) -> Result<()> {
    let metadata = value_metadata_of_input_type(&input.input_type)
        .with_context(|| format!("input '{}'", input.NAME))?;

    // See `40-Bool Input Global Variable.md`
    let encoding = ubo_encoding(&metadata).with_context(|| format!("input '{}'", input.NAME))?;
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
    Ok(())
}

/// The signature input an ISF input declares: named after the input, typed by
/// its logical data type, carrying the label + metadata (range, default,
/// options) from the ISF JSON. Image inputs get a plain `Image` pin; audio
/// inputs get none (they become capture nodes, not pins).
pub(super) fn input_pin_of_isf_input(
    input: &isf::VariableBlueprint,
) -> Result<Option<InputPin<TypedAtConstruction>>> {
    Ok(match &input.input_type {
        isf::InputType::Image {} => Some(InputPin::new_typed(input.NAME.clone(), DataType::Image)),
        isf::InputType::Audio { .. } | isf::InputType::AudioFFT { .. } => None,
        _ => {
            let display_name = input.LABEL.as_ref().unwrap_or(&input.NAME).clone();
            let metadata = value_metadata_of_input_type(&input.input_type)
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
fn value_metadata_of_input_type(input_type: &isf::InputType) -> Result<ValueMetadata> {
    Ok(match input_type {
        isf::InputType::Float {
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
                .map(|components| {
                    ColorValue::new(
                        components[0] as f32,
                        components[1] as f32,
                        components[2] as f32,
                        components[3] as f32,
                    )
                })
                .unwrap_or(ColorMetadata::default().default),
            identity: IDENTITY.map(|components| {
                ColorValue::new(
                    components[0] as f32,
                    components[1] as f32,
                    components[2] as f32,
                    components[3] as f32,
                )
            }),
        }),
        isf::InputType::Point2D {
            DEFAULT,
            IDENTITY,
            MIN,
            MAX,
        } => ValueMetadata::Vec2(Vec2Metadata {
            default: DEFAULT
                .map(|components| glam::DVec2::new(components[0], components[1]))
                .unwrap_or(Vec2Metadata::default().default),
            identity: IDENTITY.map(|components| glam::DVec2::new(components[0], components[1])),
            min: MIN.map(|components| glam::DVec2::new(components[0], components[1])),
            max: MAX.map(|components| glam::DVec2::new(components[0], components[1])),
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
