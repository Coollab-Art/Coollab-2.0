//! Turns `isf.meta.INPUTS` and `isf.meta.IMPORTED` into graph-desc nodes and
//! ShaderCodeBuilder declarations.

use super::compile::{ImageInputClassification, SHARED_BIND_GROUP, ShaderCodeBuilder};
use super::parse as isf;
use crate::error::*;
use crate::glsl::{glsl_type, ubo_type_override};
use runtime_desc::prelude::*;
use runtime_desc::wgpu;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use utils::{contains_keyword, format_base36, stable_hash_two_strings};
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
    uniforms: &mut Vec<UniformDesc>,
    graph_desc: &mut RuntimeGraphDesc,
) {
    // Comments have already been stripped, so any keyword we see is genuinely used by the shader.
    // TODO(ISF) by-name match, not scope-aware: a user variable named TIME/FRAMEINDEX/DATE
    // would spuriously emit the builtin uniform. Fixing needs AST scope analysis (a naive
    // AST identifier scan has the same false positive); doesn't occur in real ISF shaders.
    // See `79-GLSL AST.md`.
    let uses_time = contains_keyword(combined_code, "TIME");
    let uses_timedelta = contains_keyword(combined_code, "TIMEDELTA");
    if uses_time || uses_timedelta {
        let time_var_id = VariableId(format!(
            "Time@{}",
            format_base36(stable_hash_two_strings(isf_name, "TIME"))
        ));
        graph_desc.add_variable(
            time_var_id.clone(),
            NamedVariable {
                name: "Time".to_owned(),
                value: ValueWithMetadata::Time(TimeValue::ZERO, TimeMetadata::default()),
            },
        );
        if uses_timedelta {
            add_builtin_uniform(
                code_builder,
                uniforms,
                "float",
                "TIMEDELTA",
                UniformSourceDesc::BlackboardVariable {
                    id: time_var_id.clone(),
                    field: Some(VariableField::Time(TimeField::DeltaTime)),
                },
            );
        }
        if uses_time {
            add_builtin_uniform(
                code_builder,
                uniforms,
                "float",
                "TIME",
                UniformSourceDesc::BlackboardVariable {
                    id: time_var_id,
                    field: Some(VariableField::Time(TimeField::Time)),
                },
            );
        }
    }

    if contains_keyword(combined_code, "FRAMEINDEX") {
        let frame_index_var_id = VariableId(format!(
            "FrameIndex@{}",
            format_base36(stable_hash_two_strings(isf_name, "FRAMEINDEX"))
        ));
        graph_desc.add_variable(
            frame_index_var_id.clone(),
            NamedVariable {
                name: "Frame Index".to_owned(),
                value: ValueWithMetadata::FrameIndex(
                    FrameIndexValue::ZERO,
                    FrameIndexMetadata::default(),
                ),
            },
        );
        add_builtin_uniform(
            code_builder,
            uniforms,
            "int",
            "FRAMEINDEX",
            UniformSourceDesc::BlackboardVariable {
                id: frame_index_var_id,
                field: None,
            },
        );
    }

    if contains_keyword(combined_code, "DATE") {
        add_builtin_uniform(
            code_builder,
            uniforms,
            "vec4",
            "DATE",
            UniformSourceDesc::BlackboardVariable {
                id: VariableId("/Exposed/date".to_owned()),
                field: None,
            },
        );
    }
}

fn add_builtin_uniform(
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut Vec<UniformDesc>,
    glsl_type: &str,
    isf_name: &str,
    source: UniformSourceDesc,
) {
    code_builder.add_ubo_fields(&format!("{glsl_type} {isf_name};\n"));
    uniforms.push(UniformDesc {
        offset: 0, // Will be set later once we have the full shader code
        source,
    });
}

pub(super) fn add_isf_variable_inputs(
    isf: &isf::Isf,
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut Vec<UniformDesc>,
    graph_desc: &mut RuntimeGraphDesc,
    isf_name: &str,
) -> Result<HashMap<String, VariableId>> {
    let mut var_name_in_code_to_var_id = HashMap::<String, VariableId>::new();
    for input in isf.meta.INPUTS.iter() {
        if !matches!(
            input.metadata,
            isf::Metadata::Image {} | isf::Metadata::Audio { .. } | isf::Metadata::AudioFFT { .. }
        ) {
            let (name_in_code, variable_id) =
                add_blackboard_variable(code_builder, input, uniforms, graph_desc, isf_name)?;
            var_name_in_code_to_var_id.insert(name_in_code, variable_id);
        }
    }
    Ok(var_name_in_code_to_var_id)
}

/// Every ISF image input becomes an `InputPin` entry on `graph_desc`. The
/// linker is responsible for wiring each pin (or filling it with the magenta
/// debug signal via `finalize_for_runtime`). Returns a classification of which
/// pin (if any) matches the ISF naming conventions for Modifier / Transition
/// primaries; everything else is an auxiliary image input.
pub(super) fn add_isf_image_inputs(
    isf: &isf::Isf,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<BindGroupEntryDesc>,
    shared_next_binding: &mut u32,
    graph_desc: &mut RuntimeGraphDesc,
) -> ImageInputClassification {
    let mut classification = ImageInputClassification::default();
    for input in isf.meta.INPUTS.iter() {
        if matches!(input.metadata, isf::Metadata::Image {}) {
            let pin_index = graph_desc.add_input_pin(input.NAME.clone());
            shared_image_entries.push(BindGroupEntryDesc::Texture2d(Texture2dDesc {
                source: DataSource::InputPin { pin_index },
                filter: wgpu::FilterMode::Linear,
            }));
            code_builder.add_texture_2d(&input.NAME, SHARED_BIND_GROUP, *shared_next_binding);
            *shared_next_binding += 3;

            match input.NAME.as_str() {
                "inputImage" => classification.input_image_pin = Some(pin_index),
                "startImage" => classification.start_image_pin = Some(pin_index),
                "endImage" => classification.end_image_pin = Some(pin_index),
                _ => classification.auxiliary_image_pin_indices.push(pin_index),
            }
        }
    }
    classification
}

/// Each audio input gets its own AudioCapture node (+ FFT node for audioFFT). They bind as
/// textures just like image inputs. See `56-ISF Audio.md`.
pub(super) fn add_isf_audio_inputs(
    isf: &isf::Isf,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<BindGroupEntryDesc>,
    shared_next_binding: &mut u32,
    graph_desc: &mut RuntimeGraphDesc,
) {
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
            shared_next_binding,
            shared_image_entries,
            graph_desc,
        );
    }
}

pub(super) fn add_imported_images(
    isf: &isf::Isf,
    path_to_folder_containing_node: &Path,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<BindGroupEntryDesc>,
    shared_next_binding: &mut u32,
    graph_desc: &mut RuntimeGraphDesc,
) -> Result<()> {
    let Some(imported) = &isf.meta.IMPORTED else {
        return Ok(());
    };
    for kv in imported {
        // TODO(ISF) display error to isf dev if "path" is an absolute path
        let abs_path = path_to_folder_containing_node
            .join(Path::new(&kv.1.PATH))
            .canonicalize()
            .map_err(|e| {
                format!(
                    "IMPORTED image '{}': file '{}' not found relative to '{}': {e}",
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
            shared_next_binding,
            shared_image_entries,
            graph_desc,
        );
    }
    Ok(())
}

/// Uses 1:1 UV sampling (`add_texture_2d`); see `73-IMPORTED Image Sampling.md`.
fn add_image_node(
    code_builder: &mut ShaderCodeBuilder,
    name: &str,
    label: String,
    path: std::path::PathBuf,
    next_binding: &mut u32,
    entries: &mut Vec<BindGroupEntryDesc>,
    graph_desc: &mut RuntimeGraphDesc,
) {
    let node_idx = graph_desc.add_node(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
        label: Some(label),
        path: DataSource::Constant(Value::Path(PathValue::new(path))),
        is_hot_reloaded: false, // TODO(ISF) should be true? Or configurable? Or hot reloaded if in isf dev mode?
    }));
    entries.push(BindGroupEntryDesc::Texture2d(Texture2dDesc {
        source: DataSource::NodeOutput(node_idx),
        filter: wgpu::FilterMode::Linear,
    }));

    code_builder.add_texture_2d(name, SHARED_BIND_GROUP, *next_binding);
    *next_binding += 3;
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
    next_binding: &mut u32,
    entries: &mut Vec<BindGroupEntryDesc>,
    graph_desc: &mut RuntimeGraphDesc,
) {
    let default_input_duration = Duration::from_millis(100);
    let output_sample_count = output_sample_count.unwrap_or(256);

    let texture_node_idx = match kind {
        AudioNodeKind::Fft => {
            // For FFT: AudioInput passes through the full input window (no downsampling).
            // FFT operates on single-channel Buffer, so it's wrapped in PerChannel to handle
            // multi-channel audio automatically.
            let capture_idx = graph_desc.add_node(RuntimeNodeDesc::AudioInput(RtnAudioInputDesc {
                label: Some(format!("Audio input for '{name}'")),
                input_duration: default_input_duration,
                output_sample_count: None, // Pass all samples to the FFT node
            }));
            graph_desc.add_node(RuntimeNodeDesc::PerChannel(RtnPerChannelDesc {
                input_node: capture_idx,
                inner_node: Box::new(RuntimeNodeDesc::FFT(RtnFFTDesc {
                    label: Some(format!("FFT for '{name}'")),
                    input_node: capture_idx,
                    output_sample_count,
                })),
            }))
        }
        AudioNodeKind::Volume => {
            // Use PerChannel(AudioVolume) to compute RMS on each channel, producing a
            // 1-pixel-wide texture with one row per channel.
            let capture_idx = graph_desc.add_node(RuntimeNodeDesc::AudioInput(RtnAudioInputDesc {
                label: Some(format!("Audio input for '{name}'")),
                input_duration: default_input_duration,
                output_sample_count: None, // Pass all samples to the Audio Volume node
            }));
            graph_desc.add_node(RuntimeNodeDesc::PerChannel(RtnPerChannelDesc {
                input_node: capture_idx,
                inner_node: Box::new(RuntimeNodeDesc::AudioVolume(RtnAudioVolumeDesc {
                    label: Some(format!("Audio Volume for '{name}'")),
                    input_node: capture_idx,
                })),
            }))
        }
        AudioNodeKind::Waveform => {
            graph_desc.add_node(RuntimeNodeDesc::AudioInput(RtnAudioInputDesc {
                label: Some(format!("Audio input for '{name}'")),
                input_duration: default_input_duration,
                output_sample_count: Some(output_sample_count),
            }))
        }
    };

    entries.push(BindGroupEntryDesc::Texture2d(Texture2dDesc {
        source: DataSource::NodeOutput(texture_node_idx),
        filter: wgpu::FilterMode::Linear,
    }));
    match kind {
        AudioNodeKind::Fft | AudioNodeKind::Volume => {
            // FFT and volume values are already in 0..1 range, no centering needed.
            code_builder.add_texture_2d_audio_raw(name, SHARED_BIND_GROUP, *next_binding);
        }
        AudioNodeKind::Waveform => {
            // Raw waveform oscillates between -1 and 1, center around 0.5.
            code_builder.add_texture_2d_audio_waveform(name, SHARED_BIND_GROUP, *next_binding);
        }
    }
    *next_binding += 3;
}

/// Returns `(name_in_code, variable_id)` - the shader uses NAME in the code,
/// but the Blackboard uses a human-readable ID based on LABEL with a deterministic suffix
/// derived from the node name + variable name (so IDs are stable across recompilations).
/// See `64-Project Save-Load.md`.
fn add_blackboard_variable(
    code_builder: &mut ShaderCodeBuilder,
    input: &isf::VariableBlueprint,
    uniforms: &mut Vec<UniformDesc>,
    rtgraph_desc: &mut RuntimeGraphDesc,
    isf_name: &str,
) -> Result<(String, VariableId)> {
    let display_name = input.LABEL.as_ref().unwrap_or(&input.NAME).clone();
    let deterministic_suffix = format_base36(stable_hash_two_strings(isf_name, &input.NAME));
    let variable_id = VariableId(format!("{display_name}@{deterministic_suffix}"));

    let value_with_metadata = value_with_metadata_from_isf_metadata(&input.metadata)
        .map_err(|error| format!("input '{}': {error}", input.NAME))?;
    let value_ref = value_with_metadata.value();

    // See `40-Bool Input Global Variable.md`
    let (ubo_glsl_type, ubo_field_name) =
        if let Some((ubo_type, conversion_code)) = ubo_type_override(&value_ref) {
            let prefixed = format!("_coollab_ubo_{}", input.NAME);
            let converted = conversion_code.replace("{name}", &prefixed);
            code_builder.ubo_type_conversions += &format!(
                "{glsl_type} {name} = {converted};\n",
                glsl_type = glsl_type(&value_ref),
                name = input.NAME
            );
            (ubo_type, prefixed)
        } else {
            (glsl_type(&value_ref), input.NAME.clone())
        };
    code_builder.add_ubo_fields(format!("{ubo_glsl_type} {ubo_field_name};\n").as_str());

    uniforms.push(UniformDesc {
        offset: 0, // Will be set later once we have the full shader code
        source: UniformSourceDesc::BlackboardVariable {
            id: variable_id.clone(),
            field: None,
        },
    });

    rtgraph_desc.add_variable(
        variable_id.clone(),
        NamedVariable {
            name: display_name,
            value: value_with_metadata,
        },
    );

    Ok((input.NAME.clone(), variable_id))
}

/// Errors on a malformed `long` (no VALUES, or VALUES/LABELS lengths disagree).
/// Image/audio variants are handled as texture nodes elsewhere and must not reach
/// here (the caller filters them out) - guarded with `debug_assert` + `Err`.
fn value_with_metadata_from_isf_metadata(meta: &isf::Metadata) -> Result<ValueWithMetadata> {
    Ok(match meta {
        isf::Metadata::Float {
            DEFAULT,
            IDENTITY,
            MIN,
            MAX,
        } => {
            let metadata = FloatMetadata {
                default: DEFAULT.unwrap_or(FloatMetadata::default().default),
                identity: *IDENTITY,
                min: *MIN,
                max: *MAX,
                ..Default::default()
            };
            ValueWithMetadata::Float(FloatValue(metadata.default), metadata)
        }
        isf::Metadata::Bool { DEFAULT, IDENTITY } => {
            let metadata = BoolMetadata {
                default: DEFAULT.unwrap_or(BoolMetadata::default().default),
                identity: *IDENTITY,
            };
            ValueWithMetadata::Bool(BoolValue(metadata.default), metadata)
        }
        isf::Metadata::Event {} => {
            ValueWithMetadata::Event(EventValue::default(), EventMetadata {})
        }
        isf::Metadata::Long {
            DEFAULT,
            IDENTITY,
            VALUES,
            LABELS,
        } => {
            if VALUES.len() != LABELS.len() {
                return Err(format!(
                    "a 'long' input has {} VALUES but {} LABELS - they must correspond one-to-one",
                    VALUES.len(),
                    LABELS.len()
                )
                .into());
            }
            if VALUES.is_empty() {
                return Err("a 'long' input must list at least one VALUE".into());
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
            let metadata = EnumMetadata {
                default: default.clone(),
                identity,
                options,
            };
            ValueWithMetadata::Enum(default, metadata)
        }
        isf::Metadata::Color { DEFAULT, IDENTITY } => {
            let metadata = ColorMetadata {
                default: DEFAULT
                    .map(|arr| ColorValue {
                        r: arr[0],
                        g: arr[1],
                        b: arr[2],
                        a: arr[3],
                    })
                    .unwrap_or(ColorMetadata::default().default),
                identity: IDENTITY.map(|arr| ColorValue {
                    r: arr[0],
                    g: arr[1],
                    b: arr[2],
                    a: arr[3],
                }),
            };
            ValueWithMetadata::Color(metadata.default, metadata)
        }
        isf::Metadata::Point2D {
            DEFAULT,
            IDENTITY,
            MIN,
            MAX,
        } => {
            let metadata = Vec2Metadata {
                default: DEFAULT
                    .map(|arr| glam::Vec2::new(arr[0], arr[1]))
                    .unwrap_or(Vec2Metadata::default().default),
                identity: IDENTITY.map(|arr| glam::Vec2::new(arr[0], arr[1])),
                min: MIN.map(|arr| glam::Vec2::new(arr[0], arr[1])),
                max: MAX.map(|arr| glam::Vec2::new(arr[0], arr[1])),
            };
            ValueWithMetadata::Vec2(Vec2Value(metadata.default), metadata)
        }
        isf::Metadata::Image {}
        | isf::Metadata::Audio { .. }
        | isf::Metadata::AudioFFT { .. } => {
            // Handled as texture nodes, not blackboard variables - the caller filters
            // these out before calling here.
            debug_assert!(
                false,
                "value_with_metadata_from_isf_metadata called with an image/audio input"
            );
            return Err("image and audio inputs are not blackboard variables".into());
        }
    })
}
