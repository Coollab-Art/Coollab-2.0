//! What an unwired function input places, by its type: the one table of the functions a type
//! defaults to, which an input declaring none of its own takes
//! (`slots::InputSlot::default_function`). Each an entry named with its package
//! (`"coollab::Disk"`): placing an entry copies the library entry it names into the project, and
//! the entry's copy stores the copy it resolves to, which its scene places (`scene_format::Scene::default_function`). See
//! `309-Default Functions.md`.

use slots::{LeafType, ValueType};

/// The functions each type defaults to: the type of its parameter, the type it computes, and
/// the function, named with its package.
// TODO(Functions) the designed test card in place of the Checkerboard, once the shipped library
// has it.
const DEFAULT_FUNCTIONS: [(ValueType, ValueType, &str); 2] = [
    (
        ValueType::Position2D,
        ValueType::SignedDistance,
        "coollab::Disk",
    ),
    (
        ValueType::Position2D,
        ValueType::Color,
        "coollab::Checkerboard",
    ),
];

/// The function, named with its package, an unwired input of `leaf` places when it declares none;
/// `None` for a single value, and a type no function stands in for.
pub fn type_default_function(leaf: &LeafType) -> Option<&'static str> {
    let computed = leaf.value_type();
    DEFAULT_FUNCTIONS
        .iter()
        .find(|(parameter, of, _)| of == computed && leaf.form().is_function_of(*parameter))
        .map(|(_, _, path)| *path)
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
        assert_eq!(type_default_function(&shape), Some("coollab::Disk"));
        let distance = LeafType::single(ValueType::SignedDistance);
        assert_eq!(type_default_function(&distance), None);
        let curve = function_of(ValueType::Number, ValueType::SignedDistance);
        assert_eq!(type_default_function(&curve), None);
    }
}
