//! The entries the user places as one UiNode and picks among: every blend of colours is a "Blend",
//! every transition between them a "Transition", which entry implements it a choice made on the
//! UiNode. Worked out from an entry's interface, never stored: a UiNode placing a blend of colours
//! is a Blend, whatever placed it. Shape blends and blends of numbers differ in kind, not as
//! implementations of one effect, so each stays a UiNode of its own.

use slots::{Archetype, ArchetypePart, EntryId, Form, Interface, LibraryEntryId};
use utils::Result;

/// The archetype `interface` implements as one of a group: a blend or a transition of colours,
/// single or images of them. `None` for any other entry.
pub fn grouped_archetype(interface: &Interface) -> Option<Archetype> {
    let archetype = interface.archetype()?;
    let subject = match archetype {
        Archetype::Blend => ArchetypePart::BlendOver,
        Archetype::Transition => ArchetypePart::TransitionFrom,
        Archetype::Generator | Archetype::Modifier | Archetype::Sink => return None,
    };
    let subject_type = interface.input_playing(subject)?.contract.slot_type();
    let leaf = subject_type.as_leaf()?;
    let takes_colours = leaf.value_type().is_color()
        && (*leaf.form() == Form::Value || leaf.is_function_of_a_position_2d());
    takes_colours.then_some(archetype)
}

/// What a UiNode placing `entry_name`, an implementation of `archetype`, is called:
/// "Blend (Multiply)".
pub fn grouped_name(archetype: Archetype, entry_name: &str) -> String {
    format!("{} ({entry_name})", archetype.label())
}

/// The entry the menu places for `archetype`'s group before one is picked: Normal for a blend,
/// Mix Colors for a transition.
pub fn default_implementation(archetype: Archetype) -> Result<Option<LibraryEntryId>> {
    let id = match archetype {
        // Normal declares Over's id, which projects name it by.
        Archetype::Blend => "Over",
        Archetype::Transition => "Mix Colors",
        Archetype::Generator | Archetype::Modifier | Archetype::Sink => return Ok(None),
    };
    Ok(Some(LibraryEntryId::coollab(EntryId::new(id)?)))
}
