use slots::{Form, LeafType, SlotType};
use utils::{Result, unsupported_error};

/// How the runtime stores a leaf's values, derived from its form: only the runtime and what lowers
/// to it think in storage, the user and the HirGraph see forms (`306-Function Types.md`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Storage {
    Value,
    /// A function of a `Position2D`.
    Image,
    /// A function of a `Position3D`.
    Volume,
    /// A `List`.
    Buffer,
}

impl Storage {
    /// Errors on a function other than of one `Position2D` or one `Position3D`: no runtime pin
    /// stores one.
    pub fn of(leaf: &LeafType) -> Result<Self> {
        match leaf.form() {
            Form::Value => Ok(Storage::Value),
            Form::List => Ok(Storage::Buffer),
            form if form.is_image() => Ok(Storage::Image),
            form if form.is_volume() => Ok(Storage::Volume),
            Form::Function { .. } => Err(unsupported_error!(
                "storing a {}, a function other than of one position",
                SlotType::Leaf(leaf.clone())
            )),
        }
    }

    /// The form whose values this stores.
    pub fn form(self) -> Form {
        match self {
            Storage::Value => Form::Value,
            Storage::Image => Form::IMAGE,
            Storage::Volume => Form::VOLUME,
            Storage::Buffer => Form::List,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{Parameter, Parameters, ValueType};

    #[test]
    fn only_a_function_of_one_position_is_stored() {
        for storage in [
            Storage::Value,
            Storage::Image,
            Storage::Volume,
            Storage::Buffer,
        ] {
            let leaf = LeafType::of(ValueType::Number, storage.form());
            assert_eq!(Storage::of(&leaf).unwrap(), storage);
        }
        let function_of = |parameters: &[ValueType]| {
            let parameters = (parameters.iter().enumerate())
                .map(|(index, value_type)| Parameter {
                    id: format!("p{index}").into(),
                    value_type: *value_type,
                })
                .collect();
            LeafType::of(
                ValueType::Number,
                Form::Function {
                    parameters: Parameters::new(parameters).unwrap(),
                },
            )
        };
        assert!(Storage::of(&function_of(&[ValueType::Number])).is_err());
        assert!(
            Storage::of(&function_of(&[
                ValueType::Position2D,
                ValueType::Position2D
            ]))
            .is_err()
        );
    }
}
