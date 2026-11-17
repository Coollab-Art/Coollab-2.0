//! An ISF's interface, read from its header. ISF's names for a transition's
//! and an effect's inputs become archetype roles here, so nothing downstream
//! matches ISF names.

use super::inputs::value_metadata_of_input_type;
use super::parse as isf;
use runtime::operations::prelude::{DataType, IMAGE_SLOT_TYPE};
use slots::prelude::ValueMetadata;
use slots::{
    ArchetypePart, BoolWidth, ColorSpace, Encoding, FloatWidth, InputSlot, InputSlotContract,
    Interface, OptionId, OutputSlot, OutputSlotContract, Role, SlotId,
};
use utils::{OptionExt, Result, ResultExt};

const IMAGE_ENCODING: Encoding = Encoding::Color {
    width: FloatWidth::F32,
    space: ColorSpace::LinearSrgb,
};

/// One slot per ISF input but the audio ones, in INPUTS order, then the image
/// it outputs - and the ISF name of each input slot, which its shader reads
/// it by. A slot's id is its ISF name normalized.
pub(crate) fn interface_of(isf: &isf::ParsedIsf) -> Result<(Interface, Vec<String>)> {
    let inputs = &isf.header.INPUTS;
    let archetype = IsfArchetype::of(inputs);
    let output_id = SlotId::normalized_from("image");
    let ids = SlotId::normalized_distinct(
        inputs.iter().map(|input| input.NAME.as_str()),
        std::slice::from_ref(&output_id),
    );
    let mut slots = Vec::new();
    let mut names = Vec::new();
    for (input, id) in inputs.iter().zip(ids) {
        let role = archetype.role_of(&input.NAME).map(Role::Archetype);
        let slot =
            input_slot(input, id, role).with_context(|| format!("input '{}'", input.NAME))?;
        if let Some(slot) = slot {
            slots.push(slot);
            names.push(input.NAME.clone());
        }
    }
    let output = OutputSlotContract::new(output_id, IMAGE_SLOT_TYPE, Some(IMAGE_ENCODING))
        .with_role(Role::Archetype(archetype.output_part()));
    let interface = Interface {
        inputs: slots,
        outputs: vec![OutputSlot::new(output)],
    };
    interface.signature().verify()?;
    Ok((interface, names))
}

/// What the ISF spec makes a shader by the names of its inputs: a transition
/// takes `startImage`, `endImage` and `progress`, an effect `inputImage`.
#[derive(Clone, Copy)]
enum IsfArchetype {
    Generator,
    Effect,
    Transition,
}

impl IsfArchetype {
    fn of(inputs: &[isf::VariableBlueprint]) -> Self {
        let has = |name: &str, is_wanted_type: fn(&isf::InputType) -> bool| {
            inputs
                .iter()
                .any(|input| input.NAME == name && is_wanted_type(&input.input_type))
        };
        let is_image = |input_type: &isf::InputType| matches!(input_type, isf::InputType::Image {});
        let is_float =
            |input_type: &isf::InputType| matches!(input_type, isf::InputType::Float { .. });
        if has("startImage", is_image) && has("endImage", is_image) && has("progress", is_float) {
            IsfArchetype::Transition
        } else if has("inputImage", is_image) {
            IsfArchetype::Effect
        } else {
            IsfArchetype::Generator
        }
    }

    fn role_of(self, input_name: &str) -> Option<ArchetypePart> {
        match (self, input_name) {
            (IsfArchetype::Transition, "startImage") => Some(ArchetypePart::TransitionFrom),
            (IsfArchetype::Transition, "endImage") => Some(ArchetypePart::TransitionTo),
            (IsfArchetype::Transition, "progress") => Some(ArchetypePart::TransitionProgress),
            (IsfArchetype::Effect, "inputImage") => Some(ArchetypePart::ModifierInput),
            _ => None,
        }
    }

    fn output_part(self) -> ArchetypePart {
        match self {
            IsfArchetype::Generator => ArchetypePart::GeneratorOutput,
            IsfArchetype::Effect => ArchetypePart::ModifierOutput,
            IsfArchetype::Transition => ArchetypePart::TransitionOutput,
        }
    }
}

/// The slot an ISF input declares, typed by its logical data type, carrying
/// its label and its editing metadata (range, default, options). Audio inputs
/// declare none: they become capture nodes.
fn input_slot(
    input: &isf::VariableBlueprint,
    id: SlotId,
    role: Option<Role>,
) -> Result<Option<InputSlot>> {
    let (slot_type, encoding, editing) = match &input.input_type {
        isf::InputType::Audio { .. } | isf::InputType::AudioFFT { .. } => return Ok(None),
        isf::InputType::Image {} => (IMAGE_SLOT_TYPE, IMAGE_ENCODING, None),
        input_type => {
            let metadata = value_metadata_of_input_type(input_type)?;
            let slot_type = DataType::of_value(&metadata.default_value())
                .as_slot()
                .with_internal_context(|| {
                    format!("a {} value is no slot", metadata.variant_name())
                })?
                .clone();
            (slot_type, value_encoding(input_type)?, Some(metadata))
        }
    };
    let mut contract = InputSlotContract::new(id, slot_type, vec![encoding]);
    contract.role = role;
    if let Some(ValueMetadata::Enum(metadata)) = &editing {
        contract.options = OptionId::normalized_distinct(
            metadata
                .options
                .iter()
                .map(|option| option.as_string.as_str()),
            &[],
        );
    }
    Ok(Some(InputSlot {
        contract,
        label: Some(input.LABEL.clone().unwrap_or_else(|| input.NAME.clone())),
        description: None,
        editing,
    }))
}

/// The uniform encoding an ISF value input is declared with: a GLSL `bool`
/// can't be in a uniform block, so a bool is a `uint`.
fn value_encoding(input_type: &isf::InputType) -> Result<Encoding> {
    Ok(match input_type {
        isf::InputType::Float { .. } => Encoding::Number(FloatWidth::F32),
        isf::InputType::Bool { .. } => Encoding::Bool(BoolWidth::U32),
        isf::InputType::Event {} => Encoding::Event(BoolWidth::U32),
        isf::InputType::Long { .. } => Encoding::Enum,
        isf::InputType::Point2D { .. } => Encoding::Vector2(FloatWidth::F32),
        isf::InputType::Color { .. } => Encoding::Color {
            width: FloatWidth::F32,
            space: ColorSpace::LinearSrgb,
        },
        isf::InputType::Image {}
        | isf::InputType::Audio { .. }
        | isf::InputType::AudioFFT { .. } => {
            return Err(utils::internal_error!(
                "an ISF image or audio input has no value encoding"
            ));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_isf;
    use slots::Archetype;

    fn interface(inputs: &str) -> (Interface, Vec<String>) {
        let source = format!(
            r#"/*{{ "INPUTS": [{inputs}] }}*/ void main() {{ gl_FragColor = vec4(0.0); }}"#
        );
        interface_of(&parse_isf(&source).unwrap()).unwrap()
    }

    #[test]
    fn the_isf_names_of_a_transition_s_inputs_make_it_a_transition() {
        let (interface, _) = interface(
            r#"{ "NAME": "startImage", "TYPE": "image" },
               { "NAME": "endImage", "TYPE": "image" },
               { "NAME": "progress", "TYPE": "float" }"#,
        );
        assert_eq!(interface.archetype(), Some(Archetype::Transition));
    }

    /// A shader that merely has a `progress` input is no transition.
    #[test]
    fn a_progress_input_alone_plays_no_role() {
        let (interface, _) = interface(
            r#"{ "NAME": "inputImage", "TYPE": "image" },
               { "NAME": "progress", "TYPE": "float" }"#,
        );
        assert_eq!(interface.archetype(), Some(Archetype::Modifier));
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
        assert_eq!(ids, ["my_input", "my_input_2", "image_2"]);
        assert_eq!(names, ["myInput", "my_input", "image"]);
    }

    #[test]
    fn a_long_input_s_labels_become_its_options() {
        let (interface, _) = interface(
            r#"{ "NAME": "mode", "TYPE": "long", "VALUES": [0, 1], "LABELS": ["Soft Light", "soft light"] }"#,
        );
        let options: Vec<&str> = interface.inputs[0]
            .contract
            .options
            .iter()
            .map(OptionId::as_str)
            .collect();
        assert_eq!(options, ["soft_light", "soft_light_2"]);
    }
}
