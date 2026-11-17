use crate::operations::pin::DataType;
use std::fmt;
use std::str::FromStr;
use utils::{Error, Result, unsupported_error};

/// The type a shader declares a uniform field with - the 32-bit
/// **representation** layer, as opposed to the 64-bit authoring layer
/// ([`DataType`]) the user wires in the graph. Narrowing between them happens
/// in exactly one place, `write_ubo_bytes`. See
/// `162-Value Widths and Shader Types.md` and `118-UBO Field Type Checking.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShaderType {
    Float,
    Int,
    Uint,
    Vec2,
    Vec3,
    Vec4,
    IVec2,
    IVec3,
    IVec4,
    UVec2,
    UVec3,
    UVec4,
    Mat3,
    Mat4,
}

impl ShaderType {
    /// The authoring type that feeds a field of this shader type. Many-to-one:
    /// `int` and `uint` are both authored as a single signed [`DataType::INTEGER`],
    /// and the sign/width narrowing is `write_ubo_bytes`' job.
    pub fn authoring_data_type(self) -> DataType {
        match self {
            Self::Float => DataType::NUMBER,
            Self::Int | Self::Uint => DataType::INTEGER,
            Self::Vec2 => DataType::VECTOR2,
            Self::Vec3 => DataType::VECTOR3,
            Self::Vec4 => DataType::VECTOR4,
            Self::IVec2 | Self::UVec2 => DataType::INT_VECTOR2,
            Self::IVec3 | Self::UVec3 => DataType::INT_VECTOR3,
            Self::IVec4 | Self::UVec4 => DataType::INT_VECTOR4,
            Self::Mat3 => DataType::MATRIX3,
            Self::Mat4 => DataType::MATRIX4,
        }
    }
}

/// The GLSL type name, as declared in a shader. [`FromStr`] is its exact
/// inverse - one enum, so the two directions cannot drift apart.
impl fmt::Display for ShaderType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Float => "float",
            Self::Int => "int",
            Self::Uint => "uint",
            Self::Vec2 => "vec2",
            Self::Vec3 => "vec3",
            Self::Vec4 => "vec4",
            Self::IVec2 => "ivec2",
            Self::IVec3 => "ivec3",
            Self::IVec4 => "ivec4",
            Self::UVec2 => "uvec2",
            Self::UVec3 => "uvec3",
            Self::UVec4 => "uvec4",
            Self::Mat3 => "mat3",
            Self::Mat4 => "mat4",
        };
        formatter.write_str(name)
    }
}

impl FromStr for ShaderType {
    type Err = Error;

    fn from_str(glsl_type: &str) -> Result<Self> {
        Ok(match glsl_type {
            "float" => Self::Float,
            "int" => Self::Int,
            "uint" => Self::Uint,
            "vec2" => Self::Vec2,
            "vec3" => Self::Vec3,
            "vec4" => Self::Vec4,
            "ivec2" => Self::IVec2,
            "ivec3" => Self::IVec3,
            "ivec4" => Self::IVec4,
            "uvec2" => Self::UVec2,
            "uvec3" => Self::UVec3,
            "uvec4" => Self::UVec4,
            "mat3" => Self::Mat3,
            "mat4" => Self::Mat4,
            other => {
                return Err(unsupported_error!(
                    "'{other}' is not a supported UBO field type"
                ));
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Display` and `FromStr` are the two directions the old pair of hand-kept
    /// string functions had to be kept in step by hand.
    #[test]
    fn glsl_name_round_trips() {
        for shader_type in [
            ShaderType::Float,
            ShaderType::Int,
            ShaderType::Uint,
            ShaderType::Vec2,
            ShaderType::Vec3,
            ShaderType::Vec4,
            ShaderType::IVec2,
            ShaderType::IVec3,
            ShaderType::IVec4,
            ShaderType::UVec2,
            ShaderType::UVec3,
            ShaderType::UVec4,
            ShaderType::Mat3,
            ShaderType::Mat4,
        ] {
            let name = shader_type.to_string();
            assert_eq!(
                ShaderType::from_str(&name).ok(),
                Some(shader_type),
                "{name}"
            );
        }
    }

    /// The many-to-one collapse is the point of the split: a shader's `uint`
    /// field is authored with the same signed `Int` as its `int` field.
    #[test]
    fn signed_and_unsigned_share_an_authoring_type() {
        assert_eq!(
            ShaderType::Uint.authoring_data_type(),
            ShaderType::Int.authoring_data_type()
        );
        assert_eq!(
            ShaderType::UVec3.authoring_data_type(),
            ShaderType::IVec3.authoring_data_type()
        );
    }
}
