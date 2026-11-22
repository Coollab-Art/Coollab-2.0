//! An ISF's interface, read from its header. ISF's names for a transition's
//! and an effect's inputs become archetype roles here, so nothing downstream
//! matches ISF names. See `248-Scenes Declare Slots.md`.

use super::compile::{determine_passes, pass_output_format};
use super::inputs::{ISF_BUILTINS, value_input_of_type};
use super::parse as isf;
use compiler::builtin_roles_read;
use compiler::image::rendered_image_slot;
use slots::prelude::ColorValue;
use slots::{
    AcceptedRange, Accepts, AlphaEncoding, AlphaRemoval, Archetype, ArchetypePart, BoolWidth,
    ColorAccepts, ColorParts, ColorSpace, EditingSpec, Encoding, FloatWidth, InheritedRole,
    InputSlot, InputSlotContract, Interface, NormalizedWidth, OptionId, OutputSlot,
    OutputSlotContract, Part, Produces, RadianceToColor, Role, Shape, SimpleType, SlotId,
};
use std::collections::HashSet;
use utils::{OptionExt, Result, ResultExt, internal_error};

/// What an image input accepts: what a shader reads raw from its texture, as
/// VVISF-GL uploads it, sRGB with straight alpha, at any width, an overshoot
/// kept in a float one (a FLOAT feedback buffer).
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
    for (input, id) in inputs.iter().zip(ids) {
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
        let last_pass = determine_passes(isf)
            .pop()
            .with_internal_context(|| "an ISF has at least one pass".to_owned())?;
        // ISF shaders output display colours, stored as they come: past 1
        // in a FLOAT or PERSISTENT pass, in [0, 1] in an 8-bit one.
        let (image_type, encoding) = rendered_image_slot(pass_output_format(&last_pass))?;
        OutputSlotContract::new(output_id, image_type, Produces::Fixed(encoding))
            .with_role(Role::Archetype(output_part(archetype)))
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
    let is_image = |input_type: &isf::InputType| matches!(input_type, isf::InputType::Image {});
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

/// `archetype_of` makes only these three.
fn output_part(archetype: Archetype) -> ArchetypePart {
    match archetype {
        Archetype::Transition => ArchetypePart::TransitionOutput,
        Archetype::Modifier => ArchetypePart::ModifierOutput,
        Archetype::Generator
        | Archetype::Renderer
        | Archetype::Analyzer
        | Archetype::Sink
        | Archetype::Blend => ArchetypePart::GeneratorOutput,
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
    let (slot_type, accepts, default, editing_spec) = match &input.input_type {
        isf::InputType::Audio { .. } | isf::InputType::AudioFFT { .. } => return Ok(None),
        // A display colour: light wired in is shown first, tonemapped by
        // default.
        // TODO(Color) a filter's output follows its first image input, light
        // staying light.
        isf::InputType::Image {} => (
            SimpleType::COLOR_IMAGE,
            image_accepts(),
            None,
            EditingSpec::default(),
        ),
        input_type => {
            let encoding = value_encoding(input_type)?;
            let (default, editing_spec) = value_input_of_type(input_type)?;
            (
                SimpleType::storing(&encoding, Shape::Single),
                Accepts::only(encoding),
                Some(default),
                editing_spec,
            )
        }
    };
    let mut contract = InputSlotContract::new(id, slot_type, accepts);
    contract.role = role;
    if let Some(simple) = contract.simple_mut() {
        simple.options = OptionId::normalized_distinct(
            editing_spec
                .options()
                .iter()
                .map(|option| option.as_string.as_str()),
            &[],
        );
    }
    Ok(Some(InputSlot {
        contract,
        label: Some(input.LABEL.clone().unwrap_or_else(|| input.NAME.clone())),
        description: None,
        default,
        editing_spec,
    }))
}

/// The encoding an ISF value input's slot accepts, which says its kind: the
/// 32-bit value its shader reads, which its uniform field holds - a bool as a
/// `uint` (`glsl_utils::logical_override`), an enum as an `int`
/// (`add_value_input`).
pub(super) fn value_encoding(input_type: &isf::InputType) -> Result<Encoding> {
    Ok(match input_type {
        isf::InputType::Float { .. } => Encoding::Number(FloatWidth::F32),
        isf::InputType::Bool { .. } => Encoding::Bool(BoolWidth::U32),
        isf::InputType::Event {} => Encoding::Event(BoolWidth::U32),
        isf::InputType::Long { .. } => Encoding::Enum,
        isf::InputType::Point2D { .. } => Encoding::Vector2(FloatWidth::F32),
        // The display values a host's picker gives, as VVISF-GL passes them.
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
    use slots::ColorStorage;
    use slots::{Archetype, ClockRole};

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

    /// The output is a display colour the last pass renders: in 8 bits unless
    /// it asks for floats, which keep an overshoot.
    #[test]
    fn the_output_overshoots_only_when_the_last_pass_renders_floats() {
        let output = |passes: &str| {
            let source = format!(
                r#"/*{{ "PASSES": [{passes}] }}*/ void main() {{ gl_FragColor = vec4(0.0); }}"#
            );
            let (interface, _) = interface_of_source(&source);
            let output = interface.outputs[0].contract.simple().unwrap().clone();
            let Produces::Fixed(encoding) = output.produces else {
                panic!("an ISF's output encoding is fixed");
            };
            (output.slot_type, encoding)
        };
        let color_image = SimpleType::COLOR_IMAGE;
        let (eight_bits, eight_bits_encoding) = output("{}");
        assert_eq!(eight_bits, color_image);
        assert_eq!(eight_bits_encoding.color_storage(), Some(ColorStorage::U8));
        let (floats, floats_encoding) = output(r#"{ "TARGET": "a" }, { "FLOAT": true }"#);
        assert_eq!(floats, color_image);
        assert!(!floats_encoding.is_in_range(), "a float pass overshoots");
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

    /// An input's DEFAULT is its semantics, its MIN and MAX
    /// only where a slider spans, a long's LABELS its dropdown; an image has
    /// no default, only a wire feeds it.
    #[test]
    fn an_input_s_default_stands_apart_from_how_it_is_edited() {
        use slots::ValueRange;
        use slots::prelude::{EnumValue, NumberValue, Value};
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
        assert_eq!(
            amount.editing_spec.soft_range,
            Some(ValueRange::new(-1.0, 2.0))
        );
        assert_eq!(amount.contract.simple().unwrap().domain, None);
        assert_eq!(lonely.editing_spec.soft_range, None);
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
