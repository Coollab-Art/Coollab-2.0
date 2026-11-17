//! What a shader's uniform field is, as an `Encoding`: the 32-bit width a
//! shader holds, as opposed to the 64-bit value the user wires in the graph.
//! Narrowing between them happens in one place, `write_ubo_bytes`. See
//! `162-Value Widths and Shader Types.md` and `118-UBO Field Type Checking.md`.

use crate::operations::pin::DataType;
use slots::{BoolWidth, Encoding, FloatWidth, IntWidth, SlotType};
use utils::{Result, unsupported_error};

/// The GLSL type a uniform field of `encoding` is declared with. Errors for
/// an encoding no uniform holds (a 64-bit width, a text).
pub fn glsl_type(encoding: &Encoding) -> Result<&'static str> {
    use FloatWidth::F32;
    use IntWidth::{I32, U32};
    Ok(match encoding {
        Encoding::Number(F32) => "float",
        Encoding::Integer(I32) => "int",
        Encoding::Integer(U32)
        | Encoding::Bool(BoolWidth::U32)
        | Encoding::Event(BoolWidth::U32) => "uint",
        Encoding::Vector2(F32) => "vec2",
        Encoding::Vector3(F32) => "vec3",
        Encoding::Vector4(F32) => "vec4",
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

/// The pin type feeding a uniform field of `encoding`: one value of its kind.
pub fn feeding_data_type(encoding: &Encoding) -> DataType {
    DataType::Slot(SlotType::single(encoding.kind()))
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
            feeding_data_type(&Encoding::Integer(IntWidth::U32)),
            feeding_data_type(&Encoding::Integer(IntWidth::I32))
        );
        assert_eq!(
            feeding_data_type(&Encoding::Bool(BoolWidth::U32)),
            DataType::Slot(SlotType::single(TypeKind::Bool))
        );
    }

    #[test]
    fn no_uniform_holds_a_64_bit_width() {
        assert!(glsl_type(&Encoding::Number(FloatWidth::F64)).is_err());
        assert_eq!(
            glsl_type(&Encoding::Integer(IntWidth::U32)).ok(),
            Some("uint")
        );
    }
}
