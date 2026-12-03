//! What an unwired function input places, by its type: the one table of the functions a type
//! defaults to, which an input declaring none of its own takes
//! (`slots::InputSlot::default_function`). Placing an entry copies the library entry its
//! default names into the project, and the entry's copy stores the copy it resolves to, which
//! its scene places (`scene_format::Scene::default_function`). See `309-Default Functions.md`.

use slots::{EntryId, LeafType, LibraryEntryId, ValueType};
use utils::{Result, ResultExt};

/// The functions each type defaults to: the type of its parameter, the type it computes, and
/// the function, an entry of the package `coollab`.
// TODO(Functions) the designed test card in place of the Checkerboard, once the shipped library
// has it.
const DEFAULT_FUNCTIONS: [(ValueType, ValueType, &str); 2] = [
    (ValueType::Position2D, ValueType::SignedDistance, "Disk"),
    (ValueType::Position2D, ValueType::Color, "Checkerboard"),
];

/// The function an unwired input of `leaf` places when it declares none; `None` for a single
/// value, and a type no function stands in for.
pub fn type_default_function(leaf: &LeafType) -> Result<Option<LibraryEntryId>> {
    let computed = leaf.value_type();
    let Some((_, _, id)) = (DEFAULT_FUNCTIONS.iter())
        .find(|(parameter, of, _)| of == computed && leaf.form().is_function_of(*parameter))
    else {
        return Ok(None);
    };
    let id = EntryId::new(*id).internal_context("a default function of the table")?;
    Ok(Some(LibraryEntryId::coollab(id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{Form, Parameter, Parameters};

    fn function_of(parameter: ValueType, computed: ValueType) -> LeafType {
        let parameters = Parameters::new(vec![Parameter {
            id: "x".into(),
            value_type: parameter,
        }])
        .unwrap();
        LeafType::of(computed, Form::Function { parameters })
    }

    #[test]
    fn a_shape_defaults_to_a_disk_and_a_single_value_to_nothing() {
        let shape = LeafType::of(ValueType::SignedDistance, Form::IMAGE);
        let default = type_default_function(&shape)
            .unwrap()
            .map(|id| id.to_string());
        assert_eq!(default.as_deref(), Some("coollab::Disk"));
        let distance = LeafType::single(ValueType::SignedDistance);
        assert_eq!(type_default_function(&distance).unwrap(), None);
        let curve = function_of(ValueType::Number, ValueType::SignedDistance);
        assert_eq!(type_default_function(&curve).unwrap(), None);
    }
}
