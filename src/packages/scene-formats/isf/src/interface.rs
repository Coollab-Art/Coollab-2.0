//! An ISF's interface, read from its header. ISF's names for a transition's
//! and an effect's inputs become archetype roles here, so nothing downstream
//! matches ISF names. See `248-Scenes Declare Slots.md`.

use super::compile::{PassTarget, determine_passes, output_target};
use super::inputs::{ISF_BUILTINS, value_input_of_type};
use super::parse as isf;
use compiler::builtin_roles_read;
use runtime::encoding_of_format;
use slots::prelude::ColorValue;
use slots::{
    AcceptedRange, Accepts, AlphaEncoding, AlphaRemoval, Archetype, ArchetypePart, BoolWidth,
    ColorAccepts, ColorParts, ColorSpace, Encoding, FloatWidth, InheritedRole, InputSlot,
    InputSlotContract, Interface, NormalizedWidth, OutputSlot, OutputSlotContract, Part, Produces,
    RadianceToColor, Role, Shape, SimpleType, SlotId,
};
use std::collections::HashSet;
use utils::{OptionExt, Result, ResultExt, internal_error};

/// What an image input accepts: what a shader reads raw from its texture, as
/// VVISF-GL uploads it, sRGB with straight alpha, at any width, an overshoot
/// kept in a float one (a FLOAT feedback buffer). Each is sampled as it
/// arrives, none converted to another's width: the passes render in their
/// join (`PassTarget::JoinOfImageInputs`).
pub(super) fn image_accepts() -> Accepts {
    Accepts::Color(ColorAccepts {
        color: Some(ColorParts {
            spaces: Part::List(vec![ColorSpace::Srgb]),
            alphas: Part::List(vec![AlphaEncoding::Straight]),
            widths: Part::List(vec![
                NormalizedWidth::U8,
                NormalizedWidth::U16,
                NormalizedWidth::F16,
                NormalizedWidth::F32,
            ]),
            range: AcceptedRange::Overshoot,
        }),
        radiance: None,
        alpha_removal: AlphaRemoval::default(),
        radiance_to_color: RadianceToColor::default(),
    })
}

/// One slot per ISF input but the audio ones, in INPUTS order, then one per
/// role its code reads (`roles_read`, from the `variables_read` by its
/// stages), then the image it outputs - and the ISF name each slot of an ISF
/// input is read by, in order. A slot's id is its ISF name normalized.
pub(crate) fn interface_of(
    isf: &isf::ParsedIsf,
    variables_read: &HashSet<String>,
) -> Result<(Interface, Vec<String>)> {
    let inputs = &isf.header.INPUTS;
    let archetype = archetype_of(inputs);
    let output_id = SlotId::new("image")?;
    let role_inputs = roles_read(variables_read)
        .into_iter()
        .map(InputSlot::of_inherited_role)
        .collect::<Vec<_>>();
    let taken: Vec<SlotId> = role_inputs
        .iter()
        .map(|slot| slot.contract.id.clone())
        .chain([output_id.clone()])
        .collect();
    let ids = SlotId::normalized_distinct(inputs.iter().map(|input| input.NAME.as_str()), &taken);
    let mut input_slots = Vec::new();
    let mut isf_names = Vec::new();
    let mut image_inputs = Vec::new();
    for (input, id) in inputs.iter().zip(ids) {
        if input.input_type.is_image() {
            image_inputs.push(id.clone());
        }
        let role = part_played_by(archetype, &input.NAME).map(Role::Archetype);
        let slot =
            input_slot(input, id, role).with_context(|| format!("input '{}'", input.NAME))?;
        if let Some(slot) = slot {
            input_slots.push(slot);
            isf_names.push(input.NAME.clone());
        }
    }
    input_slots.extend(role_inputs);
    let output = {
        let target = output_target(isf, &determine_passes(isf))
            .with_internal_context(|| "an ISF has at least one pass".to_owned())?;
        // ISF shaders output `Color`s, stored as they come: past 1 in a FLOAT
        // or PERSISTENT pass, in [0, 1] in a generator's 8 bits, else in the
        // join of what its image inputs received.
        let produces = match target {
            PassTarget::Format(format) => Produces::Fixed(encoding_of_format(format)?),
            PassTarget::JoinOfImageInputs => Produces::Join(image_inputs),
        };
        let part = (archetype.output_part())
            .internal_context("each archetype an ISF is of has an output")?;
        OutputSlotContract::new(output_id, SimpleType::COLOR_IMAGE, produces)
            .with_role(Role::Archetype(part))
    };
    let interface = Interface {
        inputs: input_slots,
        outputs: vec![OutputSlot::new(output)],
        functions: Vec::new(),
    };
    interface.signature().verify()?;
    Ok((interface, isf_names))
}

/// The inherited roles the code reads: its passes always render at the
/// render size, and its builtins read theirs (the date through `DATE`).
fn roles_read(variables_read: &HashSet<String>) -> Vec<InheritedRole> {
    let mut roles = vec![InheritedRole::render_size()];
    roles.extend(builtin_roles_read(variables_read, ISF_BUILTINS));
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

/// The slot an ISF input declares, carrying its label, its default and how
/// it is edited (its range, its options). Audio inputs
/// declare none: they become `DtnAudioInput`s.
fn input_slot(
    input: &isf::VariableBlueprint,
    id: SlotId,
    role: Option<Role>,
) -> Result<Option<InputSlot>> {
    let mut slot = match &input.input_type {
        isf::InputType::Audio { .. } | isf::InputType::AudioFFT { .. } => return Ok(None),
        // A `Color` only, in any of its encodings (ISF shaders were written
        // for display-referred values): `Radiance` wired in is shown as a
        // `Color` first, tonemapped by default.
        isf::InputType::Image {} => InputSlot::new(InputSlotContract::new(
            id,
            SimpleType::COLOR_IMAGE,
            image_accepts(),
        )),
        input_type => {
            let encoding = value_encoding(input_type)?;
            let (default, identity, editing_spec) = value_input_of_type(input_type)?;
            let contract = InputSlotContract::new(
                id,
                SimpleType::storing(&encoding, Shape::Single),
                Accepts::only(encoding),
            );
            InputSlot {
                identity,
                ..InputSlot::new(contract).with_default(default, editing_spec)
            }
        }
    };
    slot.contract.role = role;
    slot.label = Some(input.LABEL.clone().unwrap_or_else(|| input.NAME.clone()));
    Ok(Some(slot))
}

/// The encoding an ISF value input's slot accepts, which says its kind: the
/// 32-bit value its shader reads, which its uniform field holds - a bool as a
/// `uint` (`shader_utils::logical_override`), an enum as an `int`
/// (`add_value_input`).
pub(super) fn value_encoding(input_type: &isf::InputType) -> Result<Encoding> {
    Ok(match input_type {
        isf::InputType::Float { .. } => Encoding::Number(FloatWidth::F32),
        isf::InputType::Bool { .. } => Encoding::Bool(BoolWidth::U32),
        isf::InputType::Event {} => Encoding::Event(BoolWidth::U32),
        isf::InputType::Long { .. } => Encoding::Enum,
        isf::InputType::Point2D { .. } => Encoding::Vector2(FloatWidth::F32),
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
    use slots::{Archetype, ClockRole};
    use slots::{ColorStorage, OptionId};

    fn interface(inputs: &str) -> (Interface, Vec<String>) {
        interface_with_code(inputs, "gl_FragColor = vec4(0.0);")
    }

    fn interface_with_code(inputs: &str, main: &str) -> (Interface, Vec<String>) {
        let source = format!(r#"/*{{ "INPUTS": [{inputs}] }}*/ void main() {{ {main} }}"#);
        interface_of_source(&source)
    }

    fn interface_of_source(source: &str) -> (Interface, Vec<String>) {
        let isf = parse_isf(source).unwrap();
        let stages = ParsedStages::parse(isf.code, None).unwrap();
        interface_of(&isf, &stages.variables_read).unwrap()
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
        assert_eq!(ids, ["my_input", "my_input_2", "image_2", "render_size"]);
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

    /// What the ISF of `inputs` and `passes` outputs: always a `Color`.
    fn produced(inputs: &str, passes: &str) -> Produces {
        let source = format!(
            r#"/*{{ "INPUTS": [{inputs}], "PASSES": [{passes}] }}*/ void main() {{ gl_FragColor = vec4(0.0); }}"#
        );
        let (interface, _) = interface_of_source(&source);
        let output = interface.outputs[0].contract.simple().unwrap().clone();
        assert_eq!(output.slot_type, SimpleType::COLOR_IMAGE);
        output.produces
    }

    /// A generator renders in 8 bits unless its last pass asks for floats,
    /// which keep an overshoot.
    #[test]
    fn a_generator_overshoots_only_when_its_last_pass_renders_floats() {
        let Produces::Fixed(eight_bits) = produced("", "{}") else {
            panic!("a generator's output encoding is fixed");
        };
        assert_eq!(eight_bits.color_storage(), Some(ColorStorage::U8));
        let Produces::Fixed(floats) = produced("", r#"{ "TARGET": "a" }, { "FLOAT": true }"#)
        else {
            panic!("a FLOAT pass's output encoding is fixed");
        };
        assert!(!floats.is_in_range(), "a float pass overshoots");
    }

    /// A filter outputs the join of what each of its image inputs received,
    /// and none of its other inputs, unless its last pass fixes a format.
    #[test]
    fn a_filter_outputs_the_join_of_its_image_inputs() {
        let inputs = r#"{ "NAME": "inputImage", "TYPE": "image" },
                        { "NAME": "amount", "TYPE": "float" },
                        { "NAME": "mask", "TYPE": "image" }"#;
        assert_eq!(
            produced(inputs, "{}"),
            Produces::Join(vec![
                SlotId::new("input_image").unwrap(),
                SlotId::new("mask").unwrap()
            ])
        );
        assert!(matches!(
            produced(inputs, r#"{ "PERSISTENT": true }"#),
            Produces::Fixed(_)
        ));
    }

    /// A last pass into a TARGET renders in the buffer's format, which the
    /// first pass into it decides.
    #[test]
    fn a_last_pass_into_a_buffer_outputs_its_buffer_s_encoding() {
        let inputs = r#"{ "NAME": "inputImage", "TYPE": "image" }"#;
        let Produces::Fixed(floats) = produced(
            inputs,
            r#"{ "TARGET": "a", "FLOAT": true }, { "TARGET": "a" }"#,
        ) else {
            panic!("a FLOAT buffer's encoding is fixed");
        };
        assert!(!floats.is_in_range());
        assert!(matches!(
            produced(
                inputs,
                r#"{ "TARGET": "a" }, { "TARGET": "a", "FLOAT": true }"#
            ),
            Produces::Join(_)
        ));
    }

    #[test]
    fn a_long_input_s_labels_become_its_options() {
        let (interface, _) = interface(
            r#"{ "NAME": "mode", "TYPE": "long", "VALUES": [0, 1], "LABELS": ["Soft Light", "soft light"] }"#,
        );
        let options: Vec<&str> = interface.inputs[0]
            .contract
            .simple()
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
        use slots::{SoftRange, ValueRange};
        let (interface, _) = interface(
            r#"{ "NAME": "amount", "TYPE": "float", "DEFAULT": 0.25, "IDENTITY": 0.0, "MIN": -1.0, "MAX": 2.0 },
               { "NAME": "lonely", "TYPE": "float", "MIN": 3.0 },
               { "NAME": "mode", "TYPE": "long", "VALUES": [10, 20], "LABELS": ["Ten", "Twenty"], "DEFAULT": 20 },
               { "NAME": "inputImage", "TYPE": "image" }"#,
        );
        let [amount, lonely, mode, image, ..] = interface.inputs.as_slice() else {
            panic!("four inputs and the render size");
        };
        assert_eq!(amount.default, Some(Value::Number(NumberValue(0.25))));
        assert_eq!(amount.identity, Some(Value::Number(NumberValue(0.0))));
        assert_eq!(
            amount.editing_spec.soft_range.both_ends(),
            Some(ValueRange::new(-1.0, 2.0))
        );
        assert_eq!(amount.contract.simple().unwrap().domain, None);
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
