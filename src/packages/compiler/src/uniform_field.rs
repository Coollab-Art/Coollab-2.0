//! What a shader's uniform field is declared as, from the `Encoding` it
//! stores: its GLSL type, and the authoring data type of that kind. The
//! field stores a 32-bit width, the user wires a 64-bit value; narrowing
//! between them happens in one place, the runtime's `write_ubo_bytes`. A
//! value of a kind no GLSL type holds (a date, an enum) is converted to one
//! before it (`convert_uniform_fields`). See
//! `162-Value Widths and Shader Types.md`, `118-UBO Field Type Checking.md` and
//! `248-Scenes Declare Slots.md`.

use runtime::operations::prelude::DataType;
use slots::{
    BoolWidth, ColorStorage, DirectionStorage, Encoding, FloatWidth, IntWidth, NormalizedWidth,
    Shape, SimpleType, SlotType, TimeEncoding, TypeKind,
};
use utils::{Result, unsupported_error};

/// Errors for an encoding no uniform holds (a 64-bit width, a text).
pub(crate) fn glsl_type_of(encoding: Encoding) -> Result<&'static str> {
    use FloatWidth::F32;
    use IntWidth::{I32, U32};
    Ok(match encoding {
        Encoding::Number(F32)
        | Encoding::Normalized(NormalizedWidth::F32)
        | Encoding::Frequency(F32)
        | Encoding::TimePoint(TimeEncoding::Seconds(F32))
        | Encoding::Duration(TimeEncoding::Seconds(F32))
        | Encoding::Angle { width: F32, .. }
        | Encoding::Rotation2D { width: F32, .. } => "float",
        Encoding::Integer(I32) => "int",
        Encoding::Integer(U32)
        | Encoding::Bool(BoolWidth::U32)
        | Encoding::Event(BoolWidth::U32) => "uint",
        Encoding::Vector2(F32)
        | Encoding::Direction2D(F32)
        | Encoding::Position2D { width: F32, .. } => "vec2",
        Encoding::Vector3(F32)
        | Encoding::Direction3D {
            storage: DirectionStorage::Float(F32),
            ..
        }
        | Encoding::Position3D { width: F32, .. } => "vec3",
        Encoding::Vector4(F32)
        | Encoding::Radiance { width: F32, .. }
        | Encoding::Color {
            storage: ColorStorage::Float { width: F32, .. },
            ..
        } => "vec4",
        Encoding::IntVector2(I32) => "ivec2",
        Encoding::IntVector3(I32) => "ivec3",
        Encoding::IntVector4(I32) => "ivec4",
        Encoding::IntVector2(U32) => "uvec2",
        Encoding::IntVector3(U32) => "uvec3",
        Encoding::IntVector4(U32) => "uvec4",
        Encoding::Matrix3(F32) => "mat3",
        Encoding::Matrix4(F32) => "mat4",
        other => return Err(unsupported_error!("a uniform field cannot hold {other:?}")),
    })
}

/// One value of the encoding's kind, a colour's with alpha where it stores
/// one.
pub(crate) fn authoring_data_type_of(encoding: Encoding) -> DataType {
    DataType::Slot(SlotType::Simple(SimpleType::storing(
        &encoding,
        Shape::Single,
    )))
}

/// The type of the value a field storing `encoding` takes, of `value_kind`
/// (`UboField::value_kind`).
pub(crate) fn value_type_of(value_kind: TypeKind, encoding: Encoding) -> DataType {
    if value_kind == encoding.kind() {
        authoring_data_type_of(encoding)
    } else {
        DataType::Slot(SlotType::single(value_kind))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::TypeKind;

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
            DataType::Slot(SlotType::single(TypeKind::Bool))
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
        assert!(glsl_type_of(direction(DirectionStorage::Mapped(NormalizedWidth::U8))).is_err());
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
