//! Turns `isf.header.INPUTS` and `isf.header.IMPORTED` into HirNodes and
//! the declarations of the shared UBO and the ShaderCodeBuilder.

use super::compile::{
    InputApplication, IsfParameters, ParsedStages, SHARED_BIND_GROUP, SharedImageEntry, WiredRead,
    WiredValueRead,
};
use super::interface::value_encoding;
use super::parse as isf;
use super::shader_code::{ShaderCodeBuilder, ValueGlobal};
use compiler::gpu_helpers::ValueRead;
use compiler::hir_graph::HirGraph;
use compiler::image::HirLoadImage;
use compiler::ir::*;
use compiler::pin::*;
use compiler::table::HirForEachColumn;
use compiler::{
    BuiltinUniform, CodeEnvironment, GlslUniformBlock, convert_implicitly, glsl_type_of_encoding,
};
use runtime::operations::prelude::{DataType, SamplerFilter};
use scene_format::FileOnDisk;
use shader_utils::{GL_SHADER_COLOR, gl_target_color, gl_texture_accepts};
use shader_utils::{logical_override, value_read_stub_glsl};
use slots::prelude::*;
use slots::{
    ChannelRole, EditingSpec, Encoding, Form, Format, InputKind, LeafType, SlotId, SlotType,
    SoftRange,
};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;
use utils::{OptionExt, Result, ResultExt, internal_error, unsupported_error, user_error};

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
) -> Result<()> {
    for (index, input) in isf.header.INPUTS.iter().enumerate() {
        if !input.input_type.is_texture() {
            let producer = producer_of_input(input_producers, &input.NAME)?;
            add_value_input(code_builder, index, input, producer, uniform_block)?;
        }
    }
    Ok(())
}

/// The value INPUTS of `isf` its `stages` read, as the passes of an ISF whose stages render images
/// read them: each through a stub its pass implements with what is wired into it - data as a
/// uniform, code called there, a function of a position read at the pixel the fragment stage
/// shades. Returns the reads of the stubs. See `345-ISF Numbers Read by Code.md`.
pub(super) fn add_pass_value_inputs(
    isf: &isf::ParsedIsf,
    stages: &ParsedStages,
    parameters: &IsfParameters,
    code_builder: &mut ShaderCodeBuilder,
    graph: &mut HirGraph,
) -> Result<Vec<WiredValueRead>> {
    let mut reads = Vec::new();
    for (index, input) in isf.header.INPUTS.iter().enumerate() {
        if input.input_type.is_texture() || !stages.variables_read.contains(&input.NAME) {
            continue;
        }
        let encoding = stored_encoding(input)?;
        let read = value_read_of(index, input, encoding, parameters)?;
        // The pixel the fragment stage shades, as the stub takes it: `gl_FragCoord` as
        // `@builtin(position)` addresses it, read before the HACK(ISF) flipping it
        // (`ShaderCodeBuilder::build`).
        let call = match read.read_as.form {
            Form::Value => format!("{}()", read.function),
            _ => format!("{}(gl_FragCoord.xy, RENDERSIZE)", read.function),
        };
        let mut global = value_global(input, encoding, &call)?;
        global.stub = Some(value_read_stub_glsl(
            &read.function,
            glsl_type_of_encoding(encoding)?,
            &read.read_as.form,
        )?);
        code_builder.value_globals.push(global);
        let producer = producer_of_input(&parameters.inputs, &input.NAME)?;
        reads.push((read, converted_to_stored(graph, producer, encoding)?));
    }
    Ok(reads)
}

/// How a pass reads the value INPUT `input`, of `index` in INPUTS, stored as `encoding`, through
/// its stub: as a single value, or applying the function wired into it as `parameters` say.
fn value_read_of(
    index: usize,
    input: &isf::VariableBlueprint,
    encoding: Encoding,
    parameters: &IsfParameters,
) -> Result<ValueRead> {
    let declared = ValueFunctionType {
        encoding: encoding.into(),
        form: Form::Value,
    };
    let read_as = match parameters.applications.get(&input.NAME) {
        Some(InputApplication {
            applied: Some(applied),
            ..
        }) => ValueFunctionType::applied(&declared, applied)?,
        Some(_) | None => declared,
    };
    Ok(ValueRead {
        function: value_input_name(index),
        read_as,
    })
}

/// `producer`, what is wired into a value input, converted to the ValueType of `encoding`, what
/// the code reading it stores (an enum into an `int`, a date into a `vec4`), before it is read. An
/// unsupported error for code computing another ValueType: nothing converts it in its code yet.
pub(super) fn converted_to_stored(
    graph: &mut HirGraph,
    producer: OutputPin<TypedAtConstruction>,
    encoding: Encoding,
) -> Result<OutputPin<TypedAtConstruction>> {
    let stored = encoding.value_type();
    match producer.pin_type() {
        PinType::ValueFunction(function) if function.encoding.value_type() != stored => {
            Err(unsupported_error!(
                "code computing a {:?} cannot be read as the {stored:?} it is stored as",
                function.encoding.value_type()
            ))
        }
        PinType::ValueFunction(_) => Ok(producer),
        PinType::Data(data_type) => {
            match (data_type.as_slot()).and_then(SlotType::single_value_type) {
                Some(taken) if *taken != stored => {
                    let holding = SlotType::Leaf(LeafType::holding(&encoding, Form::Value));
                    convert_implicitly(graph, producer, DataType::Slot(holding))
                }
                Some(_) | None => Ok(producer),
            }
        }
    }
}

/// Every ISF image input is one of the scene's interface inputs: one the shader reads through
/// its read functions (`ParsedStages::reads_image_as_function`) is a function every pass composes,
/// its texture declared where the shader reads it too (`ParsedStages::texture_read`), bound to
/// what is wired in; the others a texture every pass binds directly, in the shared group. Returns
/// the producers of the textures, then the function reads, each in INPUTS order.
pub(super) fn add_isf_image_inputs(
    isf: &isf::ParsedIsf,
    stages: &ParsedStages,
    input_producers: &HashMap<String, OutputPin<TypedAtConstruction>>,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<SharedImageEntry>,
) -> Result<(Vec<OutputPin<TypedAtConstruction>>, Vec<WiredRead>)> {
    let mut textures = Vec::new();
    let mut function_reads = Vec::new();
    for input in isf.header.INPUTS.iter() {
        if !input.input_type.is_image() {
            continue;
        }
        let producer = producer_of_input(input_producers, &input.NAME)?;
        if stages.reads_image_as_function(&input.NAME) {
            code_builder.add_function_read(&input.NAME);
            let read = stages.texture_read(&input.NAME, SamplerFilter::Linear);
            if read.access != TextureAccess::ReadFunctions {
                code_builder.add_texture_read_by_the_code(&input.NAME, SHARED_BIND_GROUP);
            }
            function_reads.push((read, producer));
            continue;
        }
        shared_image_entries.push(SharedImageEntry {
            name: input.NAME.clone(),
            producer: producer.clone(),
            accepts: gl_texture_accepts(),
        });
        code_builder.add_texture_2d(&input.NAME, SHARED_BIND_GROUP);
        textures.push(producer);
    }
    Ok((textures, function_reads))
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

/// Each audio input of `isf` ([`add_audio_images_read_as_colors`]), as a pass binds it: a texture,
/// in the shared group, as an image input it does not read as a function.
pub(super) fn add_isf_audio_inputs(
    isf: &isf::ParsedIsf,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<SharedImageEntry>,
    graph: &mut HirGraph,
) -> Result<()> {
    for (name, image) in add_audio_images_read_as_colors(isf, graph)? {
        code_builder.add_texture_2d(&name, SHARED_BIND_GROUP);
        shared_image_entries.push(SharedImageEntry {
            name,
            producer: image,
            accepts: gl_texture_accepts(),
        });
    }
    Ok(())
}

/// Each audio input of `isf`, by name, as its shader reads it: its own `HirAudioInput`, then an
/// FFT per channel for an audioFFT input, or a volume per channel for an audio input whose MAX
/// is 1, its numbers brought into 0..1 replicated to RGB, opaque, as its host's shader reads them,
/// stored at the size of its samples, which the shader's size reads ask for. See
/// `56-ISF Audio.md` and `343-ISF Captured Textures.md`.
pub(super) fn add_audio_images_read_as_colors(
    isf: &isf::ParsedIsf,
    graph: &mut HirGraph,
) -> Result<Vec<(String, OutputPin<TypedAtConstruction>)>> {
    audio_inputs(isf)
        .map(|(name, kind)| {
            let samples = add_audio_image(graph, name, kind)?;
            let to_unit_range = kind.to_unit_range_wgsl();
            let audio = SlotId::new("audio")?;
            let read = ValueFunctionType {
                encoding: Encoding::Number.into(),
                form: Form::FUNCTION_OF_A_POSITION_2D,
            };
            let color = ValueFunctionType {
                encoding: GL_SHADER_COLOR.into(),
                form: Form::FUNCTION_OF_A_POSITION_2D,
            };
            let mut function = HirValueFunction::new(
                format!(
                    "fn main(position: vec2f) -> vec4f {{
    let sample = {audio}(position){to_unit_range};
    return vec4f(sample, sample, sample, 1.0);
}}"
                ),
                "main",
                color,
                vec![(audio.clone(), read, InputKind::Ordinary)],
                CodeEnvironment::none(),
            )?;
            function
                .input_pin(audio.as_str())?
                .connect(samples.clone())?;
            let function = graph.add_node(function).into_output_pin();
            let size = graph.add_node(HirImageSize::new(samples));
            let mut stored = HirStored::stored_as(gl_target_color(Format::F32)?, size)?;
            stored.label = Some(format!("Audio image for '{name}'"));
            stored.image.connect(function)?;
            Ok((name.to_owned(), graph.add_node(stored).into_output_pin()))
        })
        .collect()
}

/// Each audio input of `isf`: its name, and what its host captures.
fn audio_inputs<'a>(isf: &'a isf::ParsedIsf) -> impl Iterator<Item = (&'a str, AudioNodeKind)> {
    (isf.header.INPUTS.iter()).filter_map(|input| {
        let kind = match &input.input_type {
            isf::InputType::Audio { MAX } => {
                let max = MAX.map(|max| max as u32);
                // MAX=1 means "give me the volume" - see `61-Volume Node and FloatNumber.md`
                if max == Some(1) {
                    AudioNodeKind::Volume
                } else {
                    AudioNodeKind::Waveform { samples: max }
                }
            }
            isf::InputType::AudioFFT { MAX } => AudioNodeKind::Fft {
                bins: MAX.map(|max| max as u32),
            },
            _ => return None,
        };
        Some((input.NAME.as_str(), kind))
    })
}
pub(super) fn add_imported_images(
    isf: &isf::ParsedIsf,
    files: &BTreeMap<String, FileOnDisk>,
    code_builder: &mut ShaderCodeBuilder,
    shared_image_entries: &mut Vec<SharedImageEntry>,
    graph: &mut HirGraph,
) -> Result<()> {
    // Uses 1:1 UV sampling (`add_texture_2d`); see `73-IMPORTED Image Sampling.md`.
    for (name, image) in load_imported_images(isf, files, graph)? {
        code_builder.add_texture_2d(&name, SHARED_BIND_GROUP);
        shared_image_entries.push(SharedImageEntry {
            name,
            producer: image,
            accepts: gl_texture_accepts(),
        });
    }
    Ok(())
}

/// Each IMPORTED image of `isf`, by name, loaded from the file of `files` its PATH names.
pub(super) fn load_imported_images(
    isf: &isf::ParsedIsf,
    files: &BTreeMap<String, FileOnDisk>,
    graph: &mut HirGraph,
) -> Result<Vec<(String, OutputPin<TypedAtConstruction>)>> {
    let Some(imported) = &isf.header.IMPORTED else {
        return Ok(Vec::new());
    };
    let mut images = Vec::with_capacity(imported.len());
    for (name, image) in imported {
        // Every file `read_beside` or a project's copy found: one missing is
        // ours to have dropped.
        let file = files.get(&image.PATH).with_internal_context(|| {
            format!(
                "IMPORTED image '{name}': no file was given for '{}'",
                image.PATH
            )
        })?;
        let path_source = graph.add_node(HirConstant::new(PathValue::new(file.path.clone())));
        // TODO(ISF) is_hot_reloaded should be true? Or configurable? Or hot reloaded if in isf dev mode?
        let mut load_image = HirLoadImage::new();
        load_image.label = Some(format!("IMPORTED image '{name}'"));
        load_image.content_hash = file.content_hash;
        load_image.path.connect(path_source);
        images.push((name.clone(), graph.add_node(load_image)));
    }
    Ok(images)
}

/// What an audio input's host captures, each with the count of samples its ISF asks for, if any.
#[derive(Clone, Copy)]
enum AudioNodeKind {
    Fft { bins: Option<u32> },
    Volume,
    Waveform { samples: Option<u32> },
}

impl AudioNodeKind {
    /// The WGSL bringing one of its samples into 0..1, appended to it: a waveform's come in
    /// -1..1, centered on 0.5 once read; FFT magnitudes and an RMS volume are read as they are.
    fn to_unit_range_wgsl(self) -> &'static str {
        match self {
            AudioNodeKind::Fft { .. } | AudioNodeKind::Volume => "",
            AudioNodeKind::Waveform { .. } => " * 0.5 + 0.5",
        }
    }
}

/// The ImageData of the samples `kind` says of the audio input `name`, one row per channel.
fn add_audio_image(
    graph: &mut HirGraph,
    name: &str,
    kind: AudioNodeKind,
) -> Result<OutputPin<TypedAtConstruction>> {
    let default_input_duration = Duration::from_millis(100);
    const DEFAULT_SAMPLE_COUNT: u32 = 256;
    // TODO(Audio) the device's own layout, which a device change would
    // recompile with: the device opens once a simulation leases it, after
    // compiling. A mono device feeds both columns (`OpAudioInput`), which
    // samples as the one row the ISF reference gives it.
    let channels = [ChannelRole::Left, ChannelRole::Right];

    let audio = match kind {
        // The FFT reads the full input window (no downsampling), and runs on
        // each channel.
        AudioNodeKind::Fft { bins } => {
            let capture = add_audio_input(graph, name, &channels, default_input_duration, None)?;
            graph.add_node(HirForEachColumn::new(
                capture,
                HirFft::new(bins.unwrap_or(DEFAULT_SAMPLE_COUNT))
                    .labeled(format!("FFT for '{name}'")),
            )?)
        }
        // The RMS of each channel: a 1-pixel-wide texture, one row per
        // channel.
        AudioNodeKind::Volume => {
            let capture = add_audio_input(graph, name, &channels, default_input_duration, None)?;
            graph.add_node(HirForEachColumn::new(
                capture,
                HirAudioVolume::new().labeled(format!("Audio Volume for '{name}'")),
            )?)
        }
        AudioNodeKind::Waveform { samples } => add_audio_input(
            graph,
            name,
            &channels,
            default_input_duration,
            Some(samples.unwrap_or(DEFAULT_SAMPLE_COUNT)),
        )?,
    };

    // Audio nodes produce channel columns; a `HirColumnsToImage` makes them a
    // real Image (type-honest - see `111-Audio as Image Node.md`).
    let mut to_image = HirColumnsToImage::of_channels(audio)?;
    to_image.label = Some(format!("Audio texture for '{name}'"));
    Ok(graph.add_node(to_image).into_output_pin())
}
fn add_audio_input(
    graph: &mut HirGraph,
    name: &str,
    channels: &[ChannelRole],
    input_duration: Duration,
    output_sample_count: Option<u32>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut capture = HirAudioInput::new(channels, input_duration, output_sample_count)?;
    capture.label = Some(format!("Audio input for '{name}'"));
    Ok(graph.add_node(capture))
}

/// Declares the shader-side UBO field for one non-image ISF input, holding what
/// its slot accepts, and records the producer feeding it. The field is named after the
/// input's `index` in INPUTS, and the shader reads it through a global `{NAME}`, as the type
/// the shader sees: an input's name is the author's, so a field named after it could take
/// the name of one of the pass's own pins (`render_size`, `size`), or one the WGSL its pass
/// reflects renames (`color1`, a keyword).
/// See `133-ISF Inputs as Boundary Ports.md`.
fn add_value_input(
    code_builder: &mut ShaderCodeBuilder,
    index: usize,
    input: &isf::VariableBlueprint,
    producer: OutputPin<TypedAtConstruction>,
    uniform_block: &mut GlslUniformBlock,
) -> Result<()> {
    let encoding = stored_encoding(input)?;
    let ubo_field_name = value_input_name(index);
    code_builder
        .value_globals
        .push(value_global(input, encoding, &ubo_field_name)?);
    uniform_block.add_field(encoding, &ubo_field_name, producer, None)
}

/// What the shader stores the value input `input` in: its encoding, but an `int` for an enum,
/// which the compiler converts to it.
fn stored_encoding(input: &isf::VariableBlueprint) -> Result<Encoding> {
    Ok(
        match value_encoding(&input.input_type)
            .with_context(|| format!("input '{}'", input.NAME))?
        {
            Encoding::Enum => Encoding::Integer,
            encoding => encoding,
        },
    )
}

/// The global the shader reads the value input `input` through, from `source`, an expression of
/// what it stores, `encoding`: as it is, or as the type the shader sees.
fn value_global(
    input: &isf::VariableBlueprint,
    encoding: Encoding,
    source: &str,
) -> Result<ValueGlobal> {
    // See `40-Bool Input Global Variable.md`
    let (glsl_type, read) = match logical_override(&encoding) {
        Some((logical_glsl_type, conversion_code)) => {
            (logical_glsl_type, conversion_code.replace("{name}", source))
        }
        None => (glsl_type_of_encoding(encoding)?, source.to_owned()),
    };
    Ok(ValueGlobal {
        glsl_type: glsl_type.to_owned(),
        name: input.NAME.clone(),
        read_expression: read,
        stub: None,
    })
}

/// The name the code reads the value INPUT of `index` in INPUTS through: its uniform field in a
/// function ([`add_value_input`]), its stub in a pass ([`add_pass_value_inputs`]).
pub(super) fn value_input_name(index: usize) -> String {
    format!("_coollab_input{index}_value")
}

/// What an ISF value input declares: its `DEFAULT`, its `IDENTITY` - the
/// value at which it leaves what it acts on unchanged - and how it is edited:
/// its `MIN` and `MAX` a soft range, not a domain (the spec lets a host send
/// a value outside them), either alone an end of it; a `long`'s VALUES and
/// LABELS a dropdown. Errors on a malformed `long` (no VALUES, or
/// VALUES/LABELS lengths disagree) or a MIN above the MAX. Image/audio
/// variants are handled as texture-producing HirNodes elsewhere and must not
/// reach here (the caller filters them out).
// TODO(Scenes) a bypass, or a fade between scenes, reading the `IDENTITY`
// (only a number's control fills from it so far).
pub(super) fn value_input_of_type(
    input_type: &isf::InputType,
) -> Result<(Value, Option<Value>, EditingSpec)> {
    let color = |[r, g, b, a]: [f64; 4]| ColorValue::new(r as f32, g as f32, b as f32, a as f32);
    let ranged = |min: Option<f64>, max: Option<f64>| -> Result<EditingSpec> {
        Ok(EditingSpec {
            soft_range: SoftRange::verified(min, max).context("reading its MIN and MAX")?,
            ..EditingSpec::default()
        })
    };
    Ok(match input_type {
        isf::InputType::Float {
            DEFAULT,
            IDENTITY,
            MIN,
            MAX,
            ..
        } => (
            Value::Number(NumberValue(DEFAULT.unwrap_or(0.0))),
            IDENTITY.map(|identity| Value::Number(NumberValue(identity))),
            ranged(*MIN, *MAX)?,
        ),
        isf::InputType::Bool {
            DEFAULT, IDENTITY, ..
        } => (
            Value::Bool(BoolValue(DEFAULT.unwrap_or(false))),
            IDENTITY.map(|identity| Value::Bool(BoolValue(identity))),
            EditingSpec::default(),
        ),
        isf::InputType::Event {} => (
            Value::Event(EventValue::default()),
            None,
            EditingSpec::default(),
        ),
        isf::InputType::Long {
            DEFAULT,
            IDENTITY,
            VALUES,
            LABELS,
            ..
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
                    shown_as: None,
                })
                .collect();
            // ISF DEFAULT is an option *value* (as_int), not a position. See `86-Enum Value Model.md`.
            let default = match DEFAULT {
                Some(as_int) => EnumValue::from_int(*as_int, &options),
                None => EnumValue::from_option(&options[0]), // VALUES is non-empty (checked above)
            };
            let identity =
                IDENTITY.map(|as_int| Value::Enum(EnumValue::from_int(as_int, &options)));
            (
                Value::Enum(default),
                identity,
                EditingSpec::of_options(options),
            )
        }
        isf::InputType::Color {
            DEFAULT, IDENTITY, ..
        } => (
            Value::Color(DEFAULT.map(color).unwrap_or(ColorValue::BLACK)),
            IDENTITY.map(|identity| Value::Color(color(identity))),
            EditingSpec::default(),
        ),
        isf::InputType::Point2D {
            DEFAULT,
            IDENTITY,
            MIN,
            MAX,
            ..
        } => (
            Value::Vector2(Vector2Value(
                DEFAULT.map(glam::DVec2::from).unwrap_or(glam::DVec2::ZERO),
            )),
            IDENTITY.map(|identity| Value::Vector2(Vector2Value(glam::DVec2::from(identity)))),
            // One range for both components, spanning both: an editing
            // spec's soft range applies to each.
            ranged(MIN.map(|[x, y]| x.min(y)), MAX.map(|[x, y]| x.max(y)))?,
        ),
        isf::InputType::Image {}
        | isf::InputType::Audio { .. }
        | isf::InputType::AudioFFT { .. } => {
            // Handled as texture-producing HirNodes, not value input ports - the caller filters
            // these out before calling here.
            return Err(internal_error!(
                "value_input_of_type called with an image/audio input"
            ));
        }
    })
}
