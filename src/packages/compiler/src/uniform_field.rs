//! What a shader's uniform field is declared as, from the `Encoding` it
//! stores: its GLSL or WGSL type, and the authoring data type of that ValueType. The
//! field stores a 32-bit width, the user wires a 64-bit value; narrowing
//! between them happens in one place, the runtime's `write_ubo_bytes`. A
//! value of a ValueType no GLSL type holds (a date, an enum) is converted to one
//! before it (`convert_uniform_fields`). See
//! `162-Value Widths and Shader Types.md`, `118-UBO Field Type Checking.md` and
//! `248-Scenes Declare Slots.md`.

use runtime::gpu::shader_type::ShaderType;
use runtime::operations::prelude::DataType;
use slots::{Encoding, Form, LeafType, SlotType, ValueType};
use utils::{Result, unsupported_error};

/// Errors for an encoding no uniform holds (a 64-bit width, a text).
pub(crate) fn glsl_type_of(encoding: Encoding) -> Result<&'static str> {
    ShaderType::of(&encoding)
        .map(ShaderType::glsl)
        .ok_or_else(|| unsupported_error!("a uniform field cannot hold {encoding:?}"))
}

/// Errors for an encoding no WGSL value holds (a 64-bit width, a text).
pub(crate) fn wgsl_type_of(encoding: &Encoding) -> Result<&'static str> {
    shader_type_of(encoding).map(ShaderType::wgsl)
}

/// The shader type holding a value of `encoding` ([`ShaderType::of`]); an unsupported error
/// where none does.
pub(crate) fn shader_type_of(encoding: &Encoding) -> Result<ShaderType> {
    ShaderType::of(encoding).ok_or_else(|| unsupported_error!("no WGSL type holds {encoding:?}"))
}

/// One value of the encoding's ValueType, a colour's with alpha where it stores
/// one.
pub(crate) fn authoring_data_type_of(encoding: Encoding) -> DataType {
    DataType::Slot(SlotType::Leaf(LeafType::holding(&encoding, Form::Value)))
}

/// The type of the value a field storing `encoding` takes, of `taken_value_type`
/// (`UboField::taken_value_type`).
pub(crate) fn value_type_of(taken_value_type: ValueType, encoding: Encoding) -> DataType {
    if taken_value_type == encoding.value_type() {
        authoring_data_type_of(encoding)
    } else {
        DataType::Slot(SlotType::single(taken_value_type))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{BoolWidth, DirectionStorage, FloatWidth, IntWidth, PercentageWidth, ValueType};

    /// A shader's `uint` field is fed by the same signed `Integer` as its
    /// `int` field: being unsigned is a domain, not a type.
    #[test]
    fn signed_and_unsigned_fields_are_fed_by_one_kind() {
        assert_eq!(
            authoring_data_type_of(Encoding::Integer(IntWidth::U32)),
            authoring_data_type_of(Encoding::Integer(IntWidth::I32))
        );
        assert_eq!(
            authoring_data_type_of(Encoding::Bool(BoolWidth::U32)),
            DataType::Slot(SlotType::single(ValueType::Bool))
        );
    }

    /// An angle in any unit is a `float`, a direction a vector, but a
    /// direction mapped into [0, 1] only an image stores.
    #[test]
    fn a_unit_or_a_frame_is_no_part_of_the_glsl_type() {
        use slots::{AngleUnit, CoordinateSpace};
        let angle = Encoding::Angle {
            width: FloatWidth::F32,
            unit: AngleUnit::Degrees,
        };
        assert_eq!(glsl_type_of(angle).ok(), Some("float"));
        let direction = |storage| Encoding::Direction3D {
            storage,
            space: CoordinateSpace::Tangent,
        };
        assert_eq!(
            glsl_type_of(direction(DirectionStorage::Float(FloatWidth::F32))).ok(),
            Some("vec3")
        );
        assert!(glsl_type_of(direction(DirectionStorage::Mapped(PercentageWidth::U8))).is_err());
    }

    #[test]
    fn no_uniform_holds_a_64_bit_width() {
        assert!(glsl_type_of(Encoding::Number(FloatWidth::F64)).is_err());
        assert_eq!(
            glsl_type_of(Encoding::Integer(IntWidth::U32)).ok(),
            Some("uint")
        );
    }
}
