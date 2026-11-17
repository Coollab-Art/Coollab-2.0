use crate::{
    Archetype, ArchetypePart, Direction, Domain, Encodings, OptionId, Role, Shape, SlotId,
    SlotType, TypeKind,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use utils::{Result, user_error};

/// The part of a slot that binds the runtime: what changes what the node
/// receives or how it behaves. Its label and editing hints are for the UI
/// only, and live beside it.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct SlotContract {
    pub id: SlotId,
    pub slot_type: SlotType,
    pub encodings: Encodings,
    pub role: Option<Role>,
    /// Values outside it are never received.
    pub domain: Option<Domain>,
    /// No condition means always used.
    pub used_when: Option<Condition>,
    /// The value shapes the code, so it is part of the function's content id
    /// and changing it recompiles.
    pub compile_time: bool,
}

/// When an input is used, read from another input's value.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Condition {
    IsTrue(SlotId),
    IsOneOf {
        slot: SlotId,
        options: Vec<OptionId>,
    },
}

/// What a function takes and gives, in order.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub struct Signature {
    pub inputs: Vec<SlotContract>,
    pub outputs: Vec<SlotContract>,
}

impl SlotContract {
    /// An input with no role, domain or condition, accepting `encodings`.
    pub fn input(id: SlotId, slot_type: SlotType, encodings: Encodings) -> Self {
        Self {
            id,
            slot_type,
            encodings,
            role: None,
            domain: None,
            used_when: None,
            compile_time: false,
        }
    }

    pub fn with_role(self, role: Role) -> Self {
        Self {
            role: Some(role),
            ..self
        }
    }
}

impl Signature {
    pub fn new() -> Self {
        Self::default()
    }

    /// Errors on the first slot that breaks a rule a declaration must follow.
    pub fn validate(&self) -> Result<()> {
        for (slots, direction) in [
            (&self.inputs, Direction::Input),
            (&self.outputs, Direction::Output),
        ] {
            verify_unique_ids(slots)?;
            for slot in slots {
                self.verify_slot(slot, direction)
                    .map_err(|error| error.context(format!("in slot `{}`", slot.id)))?;
            }
        }
        verify_archetype_parts_unique(&self.inputs, &self.outputs)
    }

    /// The archetype the slots' parts make, if any.
    pub fn archetype(&self) -> Option<Archetype> {
        let parts: Vec<ArchetypePart> = self
            .inputs
            .iter()
            .chain(&self.outputs)
            .filter_map(|slot| match &slot.role {
                Some(Role::Archetype(part)) => Some(*part),
                _ => None,
            })
            .collect();
        Archetype::of(&parts)
    }

    fn verify_slot(&self, slot: &SlotContract, direction: Direction) -> Result<()> {
        verify_encodings(slot, direction)?;
        if let Some(role) = &slot.role {
            if !role.accepts(&slot.slot_type) {
                return Err(user_error!(
                    "a {:?} slot cannot play the {role:?} role",
                    slot.slot_type
                ));
            }
            if let Role::Archetype(part) = role
                && part.direction() != direction
            {
                return Err(user_error!("{part:?} is not an {direction:?}"));
            }
            if let Role::RenderSize { for_outputs } = role
                && let Some(missing) = for_outputs
                    .iter()
                    .find(|output| !self.outputs.iter().any(|slot| &slot.id == *output))
            {
                return Err(user_error!(
                    "its render size is for `{missing}`, which is no output"
                ));
            }
        }
        if let Some(condition) = &slot.used_when {
            if direction == Direction::Output {
                return Err(user_error!(
                    "an output has no `used_when`: it is always produced"
                ));
            }
            self.verify_condition(slot, condition)?;
        }
        Ok(())
    }

    fn verify_condition(&self, slot: &SlotContract, condition: &Condition) -> Result<()> {
        let (named, options) = match condition {
            Condition::IsTrue(named) => (named, None),
            Condition::IsOneOf { slot, options } => (slot, Some(options)),
        };
        if named == &slot.id {
            return Err(user_error!("it is used when it is itself set"));
        }
        let Some(target) = self.inputs.iter().find(|input| &input.id == named) else {
            return Err(user_error!(
                "it is used depending on `{named}`, which is no input"
            ));
        };
        match (target.slot_type.kind(), options, target.slot_type.shape()) {
            (TypeKind::Bool, None, Shape::Single) => Ok(()),
            (TypeKind::Enum { options: declared }, Some(options), Shape::Single) => {
                match options.iter().find(|option| !declared.contains(option)) {
                    Some(unknown) => Err(user_error!("`{named}` has no option `{unknown}`")),
                    None => Ok(()),
                }
            }
            _ => Err(user_error!(
                "it is used depending on `{named}`, which is neither a Bool nor an Enum"
            )),
        }
    }
}

fn verify_unique_ids(slots: &[SlotContract]) -> Result<()> {
    let mut seen = HashSet::new();
    match slots.iter().find(|slot| !seen.insert(&slot.id)) {
        Some(duplicate) => Err(user_error!("two slots are named `{}`", duplicate.id)),
        None => Ok(()),
    }
}

fn verify_encodings(slot: &SlotContract, direction: Direction) -> Result<()> {
    let kind = slot.slot_type.kind();
    let declared: Vec<_> = match (&slot.encodings, direction) {
        (Encodings::Accepts(encodings), Direction::Input) => encodings.iter().collect(),
        (Encodings::Static(encoding), Direction::Output) => vec![encoding],
        (Encodings::DecidedAtRuntime, Direction::Output) => vec![],
        (encodings, direction) => {
            return Err(user_error!(
                "an {direction:?} cannot declare its encodings as {encodings:?}"
            ));
        }
    };
    let is_bundle = matches!(kind, TypeKind::Bundle(_));
    if is_bundle && !declared.is_empty() {
        return Err(user_error!("a Bundle's encodings are its members'"));
    }
    if !is_bundle && direction == Direction::Input && declared.is_empty() {
        return Err(user_error!("an input accepts at least one encoding"));
    }
    match declared.iter().find(|encoding| !encoding.is_of(kind)) {
        Some(foreign) => Err(user_error!("{foreign:?} does not store a {kind:?}")),
        None => Ok(()),
    }
}

fn verify_archetype_parts_unique(inputs: &[SlotContract], outputs: &[SlotContract]) -> Result<()> {
    let mut seen = HashSet::new();
    let duplicate = inputs
        .iter()
        .chain(outputs)
        .find_map(|slot| match &slot.role {
            Some(Role::Archetype(part)) if !seen.insert(*part) => Some(*part),
            _ => None,
        });
    match duplicate {
        Some(part) => Err(user_error!("two slots play {part:?}")),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorSpace, Encoding, FloatWidth, UnitWidth};

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    fn number(name: &str) -> SlotContract {
        SlotContract::input(
            id(name),
            SlotType::single(TypeKind::Number),
            Encodings::Accepts(vec![Encoding::Number(FloatWidth::F32)]),
        )
    }

    fn toggle(name: &str) -> SlotContract {
        SlotContract::input(
            id(name),
            SlotType::single(TypeKind::Bool),
            Encodings::Accepts(vec![Encoding::Bool]),
        )
    }

    fn image_output(name: &str) -> SlotContract {
        let encoding = Encoding::SdrColor {
            width: UnitWidth::U8,
            space: ColorSpace::Srgb,
        };
        SlotContract {
            encodings: Encodings::Static(encoding),
            ..SlotContract::input(
                id(name),
                SlotType::image(TypeKind::SdrColor).unwrap(),
                Encodings::DecidedAtRuntime,
            )
        }
    }

    fn signature(inputs: Vec<SlotContract>) -> Signature {
        Signature {
            inputs,
            outputs: vec![image_output("image")],
        }
    }

    #[test]
    fn a_well_formed_signature_validates() {
        let gated = SlotContract {
            used_when: Some(Condition::IsTrue(id("glow"))),
            ..number("glow_radius")
        };
        assert!(signature(vec![toggle("glow"), gated]).validate().is_ok());
    }

    #[test]
    fn two_inputs_cannot_share_an_id() {
        assert!(
            signature(vec![number("radius"), number("radius")])
                .validate()
                .is_err()
        );
    }

    #[test]
    fn an_encoding_must_store_its_slots_kind() {
        let wrong = SlotContract {
            encodings: Encodings::Accepts(vec![Encoding::Bool]),
            ..number("radius")
        };
        assert!(signature(vec![wrong]).validate().is_err());
    }

    #[test]
    fn an_input_cannot_declare_a_static_encoding() {
        let wrong = SlotContract {
            encodings: Encodings::DecidedAtRuntime,
            ..number("radius")
        };
        assert!(signature(vec![wrong]).validate().is_err());
    }

    #[test]
    fn a_condition_must_name_a_bool_or_enum_input() {
        let on_number = SlotContract {
            used_when: Some(Condition::IsTrue(id("radius"))),
            ..number("strength")
        };
        assert!(
            signature(vec![number("radius"), on_number])
                .validate()
                .is_err()
        );
        let on_nothing = SlotContract {
            used_when: Some(Condition::IsTrue(id("missing"))),
            ..number("strength")
        };
        assert!(signature(vec![on_nothing]).validate().is_err());
        let on_itself = SlotContract {
            used_when: Some(Condition::IsTrue(id("glow"))),
            ..toggle("glow")
        };
        assert!(signature(vec![on_itself]).validate().is_err());
    }

    #[test]
    fn a_condition_on_an_enum_names_its_options() {
        let mode = SlotContract::input(
            id("mode"),
            SlotType::single(TypeKind::Enum {
                options: vec![OptionId::new("fast").unwrap()],
            }),
            Encodings::Accepts(vec![Encoding::Enum]),
        );
        let known = SlotContract {
            used_when: Some(Condition::IsOneOf {
                slot: id("mode"),
                options: vec![OptionId::new("fast").unwrap()],
            }),
            ..number("speed")
        };
        assert!(signature(vec![mode.clone(), known]).validate().is_ok());
        let unknown = SlotContract {
            used_when: Some(Condition::IsOneOf {
                slot: id("mode"),
                options: vec![OptionId::new("slow").unwrap()],
            }),
            ..number("speed")
        };
        assert!(signature(vec![mode, unknown]).validate().is_err());
    }

    #[test]
    fn a_role_must_accept_its_slots_type() {
        assert!(
            signature(vec![number("time").with_role(Role::CurrentTime)])
                .validate()
                .is_err()
        );
    }

    #[test]
    fn an_archetype_part_is_played_once_and_on_its_side() {
        let from = || number("from").with_role(Role::Archetype(ArchetypePart::TransitionFrom));
        let twice = SlotContract {
            id: id("again"),
            ..from()
        };
        assert!(signature(vec![from(), twice]).validate().is_err());
        let on_an_output = Signature {
            inputs: vec![],
            outputs: vec![
                image_output("image").with_role(Role::Archetype(ArchetypePart::TransitionFrom)),
            ],
        };
        assert!(on_an_output.validate().is_err());
    }

    #[test]
    fn a_render_size_names_existing_outputs() {
        let size = |outputs: Vec<SlotId>| {
            SlotContract::input(
                id("size"),
                SlotType::single(TypeKind::ImageSize),
                Encodings::Accepts(vec![Encoding::ImageSize(crate::IntWidth::I32)]),
            )
            .with_role(Role::RenderSize {
                for_outputs: outputs,
            })
        };
        assert!(signature(vec![size(vec![id("image")])]).validate().is_ok());
        assert!(signature(vec![size(vec![id("depth")])]).validate().is_err());
    }

    #[test]
    fn the_archetype_comes_from_the_parts() {
        let part = |name: &str, part| number(name).with_role(Role::Archetype(part));
        let transition = Signature {
            inputs: vec![
                part("from", ArchetypePart::TransitionFrom),
                part("to", ArchetypePart::TransitionTo),
                part("progress", ArchetypePart::TransitionProgress),
            ],
            outputs: vec![
                image_output("image").with_role(Role::Archetype(ArchetypePart::TransitionOutput)),
            ],
        };
        assert_eq!(transition.archetype(), Some(Archetype::Transition));
        assert_eq!(signature(vec![]).archetype(), None);
    }
}
