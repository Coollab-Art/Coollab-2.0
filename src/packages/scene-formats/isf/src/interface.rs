//! An ISF's interface, read from its header. ISF's names for a transition's
//! and an effect's inputs become archetype roles here, so nothing downstream
//! matches ISF names. See `248-Scenes Declare Slots.md`.

use super::compile::{ParsedStages, PassTarget, determine_passes, output_target};
use super::hir_isf_render_size_expression::inputs_read_by;
use super::inputs::{ISF_AUDIO_WINDOW, ISF_BUILTINS, value_input_of_type};
use super::parse as isf;
use compiler::builtin_roles_read;
use compiler::ir::ValueFunctionType;
use shader_utils::{GL_SHADER_COLOR, GL_TEXTURE_CONVENTION, gl_target_color, gl_texture_input};
use slots::prelude::ColorValue;
use slots::{
    AcceptedEncodings, Archetype, ArchetypePart, ArgumentUse, Encoding, Form, InheritedRole,
    InputSlot, InputSlotContract, Interface, LeafType, NotAnArgument, OutputSlot,
    OutputSlotContract, ProducedEncoding, Role, SlotId,
};
use std::collections::HashSet;
use utils::{OptionExt, Result, ResultExt, internal_error};

/// One slot per ISF input but the audio ones, in INPUTS order, then one per
/// role its code reads (`roles_read`, from the `variables_read` by its
/// `stages`), then the image it outputs - and the ISF name each slot of an ISF
/// input is read by, in order. A slot's id is its ISF name normalized. Each input is read as
/// [`InputRead::of`] says.
pub(crate) fn interface_of(
    isf: &isf::ParsedIsf,
    stages: &ParsedStages,
) -> Result<(Interface, Vec<String>)> {
    let inputs = &isf.header.INPUTS;
    let archetype = archetype_of(inputs);
    let output_id = SlotId::new("image")?;
    let role_inputs = roles_read(&stages.variables_read, inputs)
        .into_iter()
        .map(InputSlot::of_inherited_role)
        .collect::<Vec<_>>();
    let taken: Vec<SlotId> = role_inputs
        .iter()
        .map(|slot| slot.contract.id.clone())
        .chain([output_id.clone()])
        .collect();
    let ids = SlotId::normalized_distinct(inputs.iter().map(|input| input.NAME.as_str()), &taken);
    let read_on_the_cpu = inputs_read_by_render_sizes(isf);
    let mut input_slots = Vec::new();
    let mut isf_names = Vec::new();
    let mut image_inputs = Vec::new();
    for (input, id) in inputs.iter().zip(ids) {
        let read = InputRead::of(input, stages, &read_on_the_cpu);
        if input.input_type.is_image() && read == InputRead::AsData {
            image_inputs.push(id.clone());
        }
        let role = part_played_by(archetype, &input.NAME).map(Role::Archetype);
        let slot =
            input_slot(input, id, role, read).with_context(|| format!("input '{}'", input.NAME))?;
        if let Some(slot) = slot {
            input_slots.push(slot);
            isf_names.push(input.NAME.clone());
        }
    }
    input_slots.extend(role_inputs);
    let output = {
        let passes = determine_passes(isf);
        let target = output_target(isf, stages.reads_some_image_as_function(), &passes)
            .with_internal_context(|| "an ISF's last pass renders into its TARGET".to_owned())?;
        let outputs_a_buffer = (passes.last()).is_some_and(|last| last.TARGET.is_some());
        // ISF shaders output `Color`s, stored as they come: past 1 in a FLOAT
        // pass, in [0, 1] in a buffer's or a generator's 8 bits, else in the
        // join of what its image inputs received.
        let output = if stages.is_a_function() && !outputs_a_buffer {
            // A function of a position returns its code, which its reader composes.
            let function = ValueFunctionType {
                encoding: GL_SHADER_COLOR.into(),
                form: Form::FUNCTION_OF_A_POSITION_2D,
            };
            OutputSlotContract::computed_by_code(output_id, function.leaf_type(), function.encoding)
        } else {
            match target {
                PassTarget::Format(format) => {
                    OutputSlotContract::stored(output_id, LeafType::IMAGE, gl_target_color(format)?)
                }
                PassTarget::JoinOfImageInputs => OutputSlotContract::new(
                    output_id,
                    LeafType::IMAGE,
                    ProducedEncoding::Join(image_inputs),
                ),
            }
        };
        let part = (archetype.output_part())
            .internal_context("each archetype an ISF is of has an output")?;
        output.with_role(Role::Archetype(part))
    };
    let interface = Interface {
        inputs: input_slots,
        outputs: vec![OutputSlot::new(output)],
    };
    interface.signature().verify()?;
    Ok((interface, isf_names))
}

/// The INPUTS a pass's WIDTH or HEIGHT reads, which the CPU evaluates: each a single value of data,
/// which no code computes.
fn inputs_read_by_render_sizes(isf: &isf::ParsedIsf) -> HashSet<String> {
    (determine_passes(isf).iter())
        .flat_map(|pass| inputs_read_by(pass.WIDTH.as_deref(), pass.HEIGHT.as_deref()))
        .collect()
}

/// The inherited roles the code reads: its passes always render at the
/// render size, and its builtins read theirs (the date through `DATE`), and its audio inputs
/// all hear one audio, over [`ISF_AUDIO_WINDOW`].
fn roles_read(
    variables_read: &HashSet<String>,
    inputs: &[isf::VariableBlueprint],
) -> Vec<InheritedRole> {
    let mut roles = vec![InheritedRole::render_size()];
    roles.extend(builtin_roles_read(variables_read, ISF_BUILTINS));
    if inputs.iter().any(|input| input.input_type.is_audio()) {
        roles.push(InheritedRole::Audio {
            history: ISF_AUDIO_WINDOW,
        });
    }
    roles
}

/// The kind of shader the ISF spec infers from the names of its inputs: a
/// transition takes `startImage`, `endImage` and `progress`, an effect (a
/// modifier) `inputImage`, and anything else is a generator.
fn archetype_of(inputs: &[isf::VariableBlueprint]) -> Archetype {
    let has = |name: &str, is_wanted_type: fn(&isf::InputType) -> bool| {
        inputs
            .iter()
            .any(|input| input.NAME == name && is_wanted_type(&input.input_type))
    };
    let is_image = isf::InputType::is_image;
    let is_float = |input_type: &isf::InputType| matches!(input_type, isf::InputType::Float { .. });
    if has("startImage", is_image) && has("endImage", is_image) && has("progress", is_float) {
        Archetype::Transition
    } else if has("inputImage", is_image) {
        Archetype::Modifier
    } else {
        Archetype::Generator
    }
}

fn part_played_by(archetype: Archetype, input_name: &str) -> Option<ArchetypePart> {
    match (archetype, input_name) {
        (Archetype::Transition, "startImage") => Some(ArchetypePart::TransitionFrom),
        (Archetype::Transition, "endImage") => Some(ArchetypePart::TransitionTo),
        (Archetype::Transition, "progress") => Some(ArchetypePart::TransitionProgress),
        (Archetype::Modifier, "inputImage") => Some(ArchetypePart::ModifierInput),
        _ => None,
    }
}

/// How an ISF's code reads one of its inputs. See `345-ISF Numbers Read by Code.md`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum InputRead {
    /// As data: an image as a texture of its own, a value the CPU reads.
    AsData,
    /// By code calling what is wired into it: an image through its read functions, a function of
    /// a position; a value as a Brick's input is, a function of a point lifted.
    ByCode,
    /// By code reading one value at no point: a value its vertex shader reads, once per corner,
    /// where no function of a point is lifted.
    ByCodeAtNoPoint,
}

impl InputRead {
    /// How the code of `stages` reads `input`: an image through its read functions where they
    /// read it so; a value as data where it is `read_on_the_cpu` (a pass's WIDTH or HEIGHT),
    /// else by code, at no point where the vertex stage reads it.
    fn of(
        input: &isf::VariableBlueprint,
        stages: &ParsedStages,
        read_on_the_cpu: &HashSet<String>,
    ) -> Self {
        let name = &input.NAME;
        if input.input_type.is_texture() {
            return if stages.reads_image_as_function(name) {
                InputRead::ByCode
            } else {
                InputRead::AsData
            };
        }
        if read_on_the_cpu.contains(name) {
            InputRead::AsData
        } else if stages.read_by_the_vertex_stage.contains(name) {
            InputRead::ByCodeAtNoPoint
        } else {
            InputRead::ByCode
        }
    }
}

/// The slot an ISF input declares, carrying its label, its default and how
/// it is edited (its range, its options). Audio inputs
/// declare none: they read the audio role (`roles_read`). An image input read by code takes a function of a
/// position. A value input read by code is read as a Brick's is: its uniform where data is wired,
/// else the code wired into it, called where the ISF runs.
fn input_slot(
    input: &isf::VariableBlueprint,
    id: SlotId,
    role: Option<Role>,
    read: InputRead,
) -> Result<Option<InputSlot>> {
    let mut slot = match &input.input_type {
        isf::InputType::Audio { .. } | isf::InputType::AudioFFT { .. } => return Ok(None),
        isf::InputType::Image {} if read == InputRead::ByCode => {
            InputSlot::new(GL_TEXTURE_CONVENTION.function_input(id))
        }
        // A `Color` only, in any of its encodings (ISF shaders were written
        // for display-referred values): `Radiance` wired in is shown as a
        // `Color` first, tonemapped by default.
        isf::InputType::Image {} => InputSlot::new(gl_texture_input(id)),
        input_type => {
            let encoding = value_encoding(input_type)?;
            let (default, identity, editing_spec) = value_input_of_type(input_type)?;
            let slot_type = LeafType::holding(&encoding, Form::Value);
            let contract = match read {
                InputRead::AsData => {
                    InputSlotContract::new(id, slot_type, AcceptedEncodings::only(encoding))
                }
                InputRead::ByCode => InputSlotContract::read_by_code(id, slot_type, encoding),
                InputRead::ByCodeAtNoPoint => {
                    InputSlotContract::read_by_code_at_no_point(id, slot_type, encoding)
                }
            };
            let mut slot = InputSlot::new(contract)
                .with_default(default, editing_spec)
                .with_identity(identity);
            // TODO(ISF) the value input of an ISF that is a function as the argument of a function
            // it is passed as, its shader called per point as a Brick's code is: read by code, it
            // could be one, but no reader needs it yet. A pass's never can be: it renders an image.
            if read != InputRead::AsData {
                slot.argument_use_override = Some(ArgumentUse::Refused(
                    NotAnArgument::NotYetSupportedByItsFormat,
                ));
            }
            slot
        }
    };
    slot.contract.role = role;
    let label = input.LABEL.clone().unwrap_or_else(|| input.NAME.clone());
    Ok(Some(slot.with_label(Some(label), None)))
}

/// The encoding an ISF value input's slot accepts, which says its ValueType: the
/// 32-bit value its shader reads, which its uniform field holds - a bool as a
/// `uint` (`shader_utils::logical_override`), an enum as an `int`
/// (`add_value_input`).
pub(super) fn value_encoding(input_type: &isf::InputType) -> Result<Encoding> {
    Ok(match input_type {
        isf::InputType::Float { .. } => Encoding::Number,
        isf::InputType::Bool { .. } => Encoding::Bool,
        isf::InputType::Event {} => Encoding::Event,
        isf::InputType::Long { .. } => Encoding::Enum,
        isf::InputType::Point2D { .. } => Encoding::Vector2,
        // The `Color` values a host's picker gives, as VVISF-GL passes them.
        isf::InputType::Color { .. } => ColorValue::ENCODING,
        isf::InputType::Image {}
        | isf::InputType::Audio { .. }
        | isf::InputType::AudioFFT { .. } => {
            return Err(internal_error!(
                "an ISF image or audio input is not a value"
            ));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::ParsedStages;
    use crate::parse_isf;
    use slots::{Archetype, ArgumentUse, ClockRole};
    use slots::{Format, Held, LeafOutput, OptionId};

    fn interface(inputs: &str) -> (Interface, Vec<String>) {
        interface_with_code(inputs, "gl_FragColor = vec4(0.0);")
    }

    fn interface_with_code(inputs: &str, main: &str) -> (Interface, Vec<String>) {
        let source = format!(r#"/*{{ "INPUTS": [{inputs}] }}*/ void main() {{ {main} }}"#);
        interface_of_source(&source)
    }

    fn interface_of_source(source: &str) -> (Interface, Vec<String>) {
        interface_with_vertex_shader(source, None)
    }

    /// [`interface_of_source`], with `vertex` as its vertex shader, if any.
    fn interface_with_vertex_shader(
        source: &str,
        vertex: Option<&str>,
    ) -> (Interface, Vec<String>) {
        let isf = parse_isf(source).unwrap();
        let stages = ParsedStages::parse(&isf, vertex).unwrap();
        interface_of(&isf, &stages).unwrap()
    }

    #[test]
    fn the_isf_names_of_a_transition_s_inputs_make_it_a_transition() {
        let (interface, _) = interface(
            r#"{ "NAME": "startImage", "TYPE": "image" },
               { "NAME": "endImage", "TYPE": "image" },
               { "NAME": "progress", "TYPE": "float" }"#,
        );
        assert_eq!(
            interface.signature().archetype(),
            Some(Archetype::Transition)
        );
    }

    /// A value input is read by code, but one a pass's WIDTH or HEIGHT reads, which the CPU
    /// evaluates: no code computes it there.
    #[test]
    fn only_an_input_no_render_size_reads_is_read_by_code() {
        let (interface, _) = interface_of_source(
            r#"/*{ "INPUTS": [{ "NAME": "size", "TYPE": "float" }, { "NAME": "amount", "TYPE": "float" }],
"PASSES": [{ "TARGET": "small", "WIDTH": "$size", "HEIGHT": "$size" }, {}] }*/
void main() { gl_FragColor = vec4(amount); }"#,
        );
        let carrier = |index: usize| interface.inputs[index].contract.leaf().unwrap().carrier();
        assert_eq!(carrier(0), slots::Carrier::Data);
        assert_eq!(carrier(1), slots::Carrier::Code);
    }

    /// No ISF input can take the argument of a function it is passed as: its value inputs are read
    /// by code, but its shader is called with their values.
    #[test]
    fn no_input_of_an_isf_can_be_an_argument() {
        let (interface, _) = interface(
            r#"{ "NAME": "amount", "TYPE": "float" },
               { "NAME": "inputImage", "TYPE": "image" }"#,
        );
        for input in &interface.inputs {
            assert!(
                matches!(input.argument_use(), ArgumentUse::Refused(_)),
                "{}",
                input.contract.id
            );
        }
    }

    /// A shader that merely has a `progress` input is no transition.
    #[test]
    fn a_progress_input_alone_plays_no_role() {
        let (interface, _) = interface(
            r#"{ "NAME": "inputImage", "TYPE": "image" },
               { "NAME": "progress", "TYPE": "float" }"#,
        );
        assert_eq!(interface.signature().archetype(), Some(Archetype::Modifier));
        assert!(interface.inputs[1].contract.role.is_none());
    }

    /// The shader reads an input by its ISF name, the rest of the app by its
    /// slot id: they must stay paired however the ids are made distinct.
    #[test]
    fn each_slot_keeps_the_isf_name_it_was_made_from() {
        let (interface, names) = interface(
            r#"{ "NAME": "myInput", "TYPE": "float" },
               { "NAME": "sound", "TYPE": "audio" },
               { "NAME": "my_input", "TYPE": "float" },
               { "NAME": "image", "TYPE": "bool" }"#,
        );
        let ids: Vec<&str> = interface
            .inputs
            .iter()
            .map(|input| input.contract.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["my_input", "my_input_2", "image_2", "render_size", "audio"]
        );
        assert_eq!(names, ["myInput", "my_input", "image"]);
    }

    /// Its passes render at the render size, so it always takes one; the date
    /// only when its code reads `DATE`.
    #[test]
    fn a_scene_takes_the_roles_its_code_reads() {
        let roles = |main: &str| -> Vec<Role> {
            interface_with_code("", main)
                .0
                .inputs
                .iter()
                .filter_map(|input| input.contract.role.clone())
                .collect()
        };
        let render_size = Role::Inherited(InheritedRole::render_size());
        assert_eq!(
            roles("gl_FragColor = vec4(0.0);"),
            std::slice::from_ref(&render_size)
        );
        assert_eq!(
            roles("gl_FragColor = vec4(0.0); /* not DATE */"),
            std::slice::from_ref(&render_size)
        );
        assert_eq!(
            roles("gl_FragColor = vec4(DATE.x);"),
            [
                render_size.clone(),
                Role::Inherited(InheritedRole::CurrentDate)
            ]
        );
        // Reading the time alone, it is not keyed by the frame index.
        assert_eq!(
            roles("gl_FragColor = vec4(TIME);"),
            [
                render_size,
                Role::Inherited(InheritedRole::Clock(ClockRole::CurrentTime))
            ]
        );
    }

    /// What the ISF of `inputs` and `passes` outputs, its code reading none of its images:
    /// always a `Color`.
    fn output(inputs: &str, passes: &str) -> LeafOutput {
        output_of_code(
            inputs,
            passes,
            "void main() { gl_FragColor = vec4(0.0); }",
            None,
        )
    }

    /// [`output`], with `code` as its GLSL and `vertex` as its vertex shader, if any.
    fn output_of_code(inputs: &str, passes: &str, code: &str, vertex: Option<&str>) -> LeafOutput {
        let source = format!(r#"/*{{ "INPUTS": [{inputs}], "PASSES": [{passes}] }}*/ {code}"#);
        let (interface, _) = interface_with_vertex_shader(&source, vertex);
        let output = interface.outputs[0].contract.leaf().unwrap().clone();
        assert_eq!(output.slot_type, LeafType::IMAGE);
        output
    }

    /// The encoding the ISF of `inputs` and `passes` outputs ([`output`]).
    fn produced(inputs: &str, passes: &str) -> ProducedEncoding {
        output(inputs, passes).encoding
    }

    /// [`produced`], by a pass whose vertex shader reads `inputImage` and `mask`: they stay
    /// textures.
    fn produced_reading_textures(inputs: &str, passes: &str) -> ProducedEncoding {
        output_of_code(
            inputs,
            passes,
            "void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage) + IMG_THIS_PIXEL(mask); }",
            Some(
                r"void main() {
                    isf_vertShaderInit();
                    gl_Position.x += IMG_SIZE(inputImage).x * IMG_SIZE(mask).x * 0.0;
                }",
            ),
        )
        .encoding
    }

    /// A filter reading its image only through the reads a function of a position can stand
    /// for is a function of a position too: it takes a function, and returns its code.
    #[test]
    fn a_filter_reading_its_image_as_a_function_is_one() {
        let source = r#"/*{ "INPUTS": [{ "NAME": "inputImage", "TYPE": "image" }] }*/
void main() { gl_FragColor = IMG_NORM_PIXEL(inputImage, isf_FragNormCoord); }"#;
        let (interface, _) = interface_of_source(source);
        let input = interface.inputs[0].contract.leaf().unwrap();
        assert_eq!(input.carrier(), slots::Carrier::Code);
        let output = interface.outputs[0].contract.leaf().unwrap();
        assert_eq!(output.carrier(), slots::Carrier::Code);
    }

    /// A user function taking a sampler is specialized for the image passed to it, its reads
    /// rewritten; a read no read function stands for (`textureGather`), and every read of a
    /// sampler the rewrite cannot follow (passed to an overloaded function), samples the image's
    /// own texture: the ISF stays a function, taking one. Only a vertex shader of its own renders
    /// an image.
    #[test]
    fn only_a_vertex_shader_makes_an_isf_render_an_image() {
        let input = r#"{ "NAME": "inputImage", "TYPE": "image" }"#;
        let carriers = |main: &str| {
            let source = format!(r#"/*{{ "INPUTS": [{input}], "PASSES": [{{}}] }}*/ {main}"#);
            let (interface, _) = interface_of_source(&source);
            let input = interface.inputs[0].contract.leaf().unwrap().carrier();
            let output = interface.outputs[0].contract.leaf().unwrap().carrier();
            (input, output)
        };
        let code = (slots::Carrier::Code, slots::Carrier::Code);
        assert_eq!(
            carriers(
                r"vec4 read(sampler2D image, vec2 uv) { return texture2D(image, uv); }
                  void main() { gl_FragColor = read(inputImage, isf_FragNormCoord); }"
            ),
            code
        );
        assert_eq!(
            carriers(
                "void main() { gl_FragColor = textureGather(inputImage, isf_FragNormCoord); }"
            ),
            code
        );
        assert_eq!(
            carriers(
                r"vec4 read(sampler2D image, vec3 uv) { return texture2D(image, uv.xy); }
                  vec4 read(sampler2D image, vec2 uv) { return texture2D(image, uv); }
                  void main() { gl_FragColor = read(inputImage, isf_FragNormCoord); }"
            ),
            code
        );
        let source = format!(
            r#"/*{{ "INPUTS": [{input}] }}*/ void main() {{ gl_FragColor = IMG_THIS_PIXEL(inputImage); }}"#
        );
        let isf = parse_isf(&source).unwrap();
        let vertex = "void main() { isf_vertShaderInit(); }";
        let stages = ParsedStages::parse(&isf, Some(vertex)).unwrap();
        assert!(!stages.is_a_function());
    }

    /// An ISF of functions returns the function of its last pass, whatever passes into buffers
    /// come before it; a last pass into a buffer returns the buffer, an image.
    #[test]
    fn an_isf_returns_a_function_unless_its_last_pass_renders_into_a_buffer() {
        for passes in ["{}", r#"{ "TARGET": "a" }, {}"#] {
            let function = output("", passes);
            assert_eq!(function.carrier(), slots::Carrier::Code, "{passes}");
            assert!(matches!(
                function.encoding,
                ProducedEncoding::Fixed(Held::Value(_))
            ));
        }
        let buffer = output("", r#"{}, { "TARGET": "a" }"#);
        assert_eq!(buffer.carrier(), slots::Carrier::Data);
        assert!(matches!(
            buffer.encoding,
            ProducedEncoding::Fixed(Held::Stored(_))
        ));
    }

    /// A buffer is stored in 8 bits, as its host stores one, unless the pass into it asks for
    /// floats, which keep an overshoot.
    #[test]
    fn a_buffer_overshoots_only_when_its_pass_renders_floats() {
        let eight_bits = output("", r#"{ "TARGET": "a" }"#);
        let ProducedEncoding::Fixed(held) = eight_bits.encoding else {
            panic!("a buffer's encoding is fixed");
        };
        assert!(held.encoding().is_in_range());
        assert_eq!(held.format(), Some(Format::UNORM8));
        let ProducedEncoding::Fixed(floats) = produced("", r#"{ "TARGET": "a", "FLOAT": true }"#)
        else {
            panic!("a FLOAT buffer's encoding is fixed");
        };
        assert!(!floats.encoding().is_in_range(), "a float pass overshoots");
    }

    /// A filter outputs the join of what each of its image inputs received,
    /// and none of its other inputs, unless its last pass fixes a format.
    #[test]
    fn a_filter_outputs_the_join_of_its_image_inputs() {
        let inputs = r#"{ "NAME": "inputImage", "TYPE": "image" },
                        { "NAME": "amount", "TYPE": "float" },
                        { "NAME": "mask", "TYPE": "image" }"#;
        assert_eq!(
            produced_reading_textures(inputs, "{}"),
            ProducedEncoding::Join(vec![
                SlotId::new("input_image").unwrap(),
                SlotId::new("mask").unwrap()
            ])
        );
        assert!(matches!(
            produced(inputs, r#"{ "PERSISTENT": true }"#),
            ProducedEncoding::Fixed(_)
        ));
    }

    /// A last pass into a TARGET renders in the buffer's format, which the
    /// first pass into it decides: 8 bits unless it is FLOAT, whatever the
    /// image inputs are, as its host stores a buffer.
    #[test]
    fn a_last_pass_into_a_buffer_outputs_its_buffer_s_encoding() {
        let inputs = r#"{ "NAME": "inputImage", "TYPE": "image" },
                        { "NAME": "mask", "TYPE": "image" }"#;
        let ProducedEncoding::Fixed(floats) = produced_reading_textures(
            inputs,
            r#"{ "TARGET": "a", "FLOAT": true }, { "TARGET": "a" }"#,
        ) else {
            panic!("a FLOAT buffer's encoding is fixed");
        };
        assert!(!floats.encoding().is_in_range());
        let ProducedEncoding::Fixed(eight_bits) = produced_reading_textures(
            inputs,
            r#"{ "TARGET": "a" }, { "TARGET": "a", "FLOAT": true }"#,
        ) else {
            panic!("a buffer's encoding is fixed");
        };
        assert_eq!(eight_bits.format(), Some(Format::UNORM8));
    }

    #[test]
    fn a_long_input_s_labels_become_its_options() {
        let (interface, _) = interface(
            r#"{ "NAME": "mode", "TYPE": "long", "VALUES": [0, 1], "LABELS": ["Soft Light", "soft light"] }"#,
        );
        let options: Vec<&str> = interface.inputs[0]
            .contract
            .leaf()
            .unwrap()
            .options
            .iter()
            .map(OptionId::as_str)
            .collect();
        assert_eq!(options, ["soft_light", "soft_light_2"]);
    }

    /// An input's DEFAULT and IDENTITY are its semantics, its MIN and MAX
    /// only where a control spans, either alone an end of it, a long's LABELS
    /// its dropdown; an image has no default, only a wire feeds it.
    #[test]
    fn an_input_s_default_stands_apart_from_how_it_is_edited() {
        use slots::prelude::{EnumValue, NumberValue, Value};
        use slots::{Dimension, SoftRange, ValueRange};
        let (interface, _) = interface(
            r#"{ "NAME": "amount", "TYPE": "float", "DEFAULT": 0.25, "IDENTITY": 0.0, "MIN": -1.0, "MAX": 2.0 },
               { "NAME": "lonely", "TYPE": "float", "MIN": 3.0 },
               { "NAME": "mode", "TYPE": "long", "VALUES": [10, 20], "LABELS": ["Ten", "Twenty"], "DEFAULT": 20 },
               { "NAME": "inputImage", "TYPE": "image" }"#,
        );
        let [amount, lonely, mode, image, ..] = interface.inputs.as_slice() else {
            panic!("four inputs and the render size");
        };
        assert_eq!(amount.contract.leaf().unwrap().domain, None);
        let [amount, lonely, mode, image] =
            [amount, lonely, mode, image].map(|input| input.fields(Dimension::Two));
        assert_eq!(amount.default, Some(Value::Number(NumberValue(0.25))));
        assert_eq!(amount.identity, Some(Value::Number(NumberValue(0.0))));
        assert_eq!(
            amount.editing_spec.soft_range.both_ends(),
            Some(ValueRange::new(-1.0, 2.0))
        );
        assert_eq!(
            lonely.editing_spec.soft_range,
            SoftRange::verified(Some(3.0), None).unwrap()
        );
        let Some(Value::Enum(selected)) = &mode.default else {
            panic!("a long defaults to one of its options");
        };
        assert_eq!(
            selected,
            &EnumValue::from_int(20, mode.editing_spec.options())
        );
        assert_eq!(mode.editing_spec.options().len(), 2);
        assert_eq!(image.default, None);
    }
}
