//! The entries the user places as one UiNode and picks among: every blend of colours is a "Blend",
//! every transition between them a "Transition"; the UiNode lets the user pick which entry
//! implements it. Worked out from an entry's interface, never stored: a UiNode placing a blend of
//! colours is a Blend, whatever placed it. Shape blends and blends of numbers differ in kind, not
//! as implementations of one effect, so each stays a UiNode of its own. See
//! `361-Grouped Blend and Transition.md`.

use crate::spots::main_pin_type;
use slots::{Archetype, EntryId, Form, Interface, LibraryEntryId};

/// A UiNode the user picks the implementation of.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Group {
    Blend,
    Transition,
}

impl Group {
    /// The archetype its implementations play.
    pub fn archetype(self) -> Archetype {
        match self {
            Group::Blend => Archetype::Blend,
            Group::Transition => Archetype::Transition,
        }
    }

    /// What the user reads it as: "Blend".
    pub fn label(self) -> &'static str {
        self.archetype().label()
    }

    /// The entry the menu places before one is picked: Normal for a blend, Mix Colors for a
    /// transition.
    pub fn default_implementation(self) -> LibraryEntryId {
        let id = match self {
            // Normal declares Over's id, which projects name it by.
            Group::Blend => "Over",
            Group::Transition => "Mix Colors",
        };
        #[expect(clippy::unwrap_used, reason = "a valid constant id")]
        LibraryEntryId::coollab(EntryId::new(id).unwrap())
    }
}

/// The group `interface` implements: a blend or a transition of colours, of a single colour or an
/// ImageFunction of them. `None` for any other entry.
pub fn group_of(interface: &Interface) -> Option<Group> {
    let archetype = interface.archetype();
    let group = match archetype? {
        Archetype::Blend => Group::Blend,
        Archetype::Transition => Group::Transition,
        Archetype::Generator | Archetype::Modifier | Archetype::Sink => return None,
    };
    let subject_type = main_pin_type(interface, archetype)?;
    let leaf = subject_type.as_leaf()?;
    let takes_colours = leaf.value_type().is_color()
        && (*leaf.form() == Form::Value || leaf.is_function_of_a_position_2d());
    takes_colours.then_some(group)
}

/// What a UiNode placing `entry_name`, an implementation of `group`, is called: "Blend (Multiply)".
pub fn grouped_name(group: Group, entry_name: &str) -> String {
    format!("{} ({entry_name})", group.label())
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{
        AcceptedEncodings, ArchetypePart, Encoding, InputSlot, InputSlotContract, LeafType,
        OutputSlot, OutputSlotContract, ProducedEncoding, Role, Side, SlotId, ValueType,
    };

    /// A scene whose pins play `parts`, each of `slot_type`.
    fn playing(parts: &[ArchetypePart], slot_type: LeafType) -> Interface {
        let mut interface = Interface {
            inputs: Vec::new(),
            outputs: Vec::new(),
        };
        for (index, part) in parts.iter().enumerate() {
            let id = SlotId::new(format!("slot_{index}")).unwrap();
            let role = Role::Archetype(*part);
            match part.side() {
                Side::Input => interface.inputs.push(InputSlot::new(
                    InputSlotContract::new(
                        id,
                        slot_type.clone(),
                        AcceptedEncodings::only(Encoding::Number),
                    )
                    .with_role(role),
                )),
                Side::Output => interface.outputs.push(OutputSlot::new(
                    OutputSlotContract::new(id, slot_type.clone(), ProducedEncoding::AtRuntime)
                        .with_role(role),
                )),
            }
        }
        interface
    }

    fn blend(slot_type: LeafType) -> Interface {
        playing(Archetype::Blend.parts(), slot_type)
    }

    #[test]
    fn the_blends_and_transitions_of_colours_are_grouped() {
        assert_eq!(
            group_of(&blend(LeafType::single(ValueType::Color))),
            Some(Group::Blend)
        );
        assert_eq!(
            group_of(&blend(LeafType::function_of_a_position_2d(
                ValueType::Radiance
            ))),
            Some(Group::Blend)
        );
        assert_eq!(
            group_of(&playing(
                Archetype::Transition.parts(),
                LeafType::single(ValueType::Color)
            )),
            Some(Group::Transition)
        );
    }

    #[test]
    fn shape_blends_number_blends_and_generators_are_no_group() {
        assert_eq!(
            group_of(&blend(LeafType::single(ValueType::SignedDistance))),
            None
        );
        assert_eq!(group_of(&blend(LeafType::single(ValueType::Number))), None);
        assert_eq!(
            group_of(&playing(
                Archetype::Generator.parts(),
                LeafType::function_of_a_position_2d(ValueType::Color)
            )),
            None
        );
    }

    #[test]
    fn every_group_has_a_default_implementation() {
        for group in [Group::Blend, Group::Transition] {
            assert!(!group.default_implementation().path().is_empty());
        }
    }
}
