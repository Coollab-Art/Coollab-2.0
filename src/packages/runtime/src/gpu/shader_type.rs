//! The 32-bit type a shader holds a value in, of each ValueType and format: the one map a
//! uniform field's GLSL, a storage array's WGSL, a buffer's elements and the compiler's
//! reflection read.

use slots::{Bits, Format, Normalisation, Packing, Scalar, ValueType};

/// A shader's type for one value, the meaning of its numbers aside (a
/// colour's transfer, an angle's unit).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, strum::EnumIter)]
pub enum ShaderType {
    F32,
    I32,
    U32,
    Vec2F32,
    Vec3F32,
    Vec4F32,
    Vec2I32,
    Vec3I32,
    Vec4I32,
    Vec2U32,
    Vec3U32,
    Vec4U32,
    Mat3F32,
    Mat4F32,
}

impl ShaderType {
    /// The type a shader holds a value of `value_type` stored in `format` in, `None` for a pair
    /// no 32-bit shader type holds: a 64-bit, a 16-bit or a normalised format, a text. A truth
    /// value is a `u32`, since a uniform block forbids `bool`; a colour without alpha a
    /// `vec4<f32>` whose alpha holds 1, as a texture's fourth channel does.
    pub fn of(value_type: ValueType, format: &Format) -> Option<ShaderType> {
        let plain_32_bits = format.bits == Bits::ThirtyTwo
            && format.normalised == Normalisation::None
            && format.packing == Packing::None;
        if !plain_32_bits {
            return None;
        }
        let components = match value_type {
            // A depth is a texture's alone, read through a depth sampler.
            ValueType::Depth
            | ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::Enum
            | ValueType::ImageSize
            | ValueType::Date
            | ValueType::ImageEncoding => return None,
            ValueType::Bool | ValueType::Event => {
                return (format.scalar == Scalar::Uint).then_some(ShaderType::U32);
            }
            value_type => value_type.component_count()?,
        };
        let scalar = match (format.scalar, value_type.is_integer()) {
            (Scalar::Float, false) | (Scalar::Int | Scalar::Uint, true) => format.scalar,
            (Scalar::Float, true) | (Scalar::Int | Scalar::Uint, false) => return None,
        };
        match (scalar, components) {
            (Scalar::Float, 1) => Some(ShaderType::F32),
            (Scalar::Float, 2) => Some(ShaderType::Vec2F32),
            (Scalar::Float, 3) => Some(ShaderType::Vec3F32),
            (Scalar::Float, 4) => Some(ShaderType::Vec4F32),
            (Scalar::Float, 9) => Some(ShaderType::Mat3F32),
            (Scalar::Float, 16) => Some(ShaderType::Mat4F32),
            (Scalar::Int, 1) => Some(ShaderType::I32),
            (Scalar::Int, 2) => Some(ShaderType::Vec2I32),
            (Scalar::Int, 3) => Some(ShaderType::Vec3I32),
            (Scalar::Int, 4) => Some(ShaderType::Vec4I32),
            (Scalar::Uint, 1) => Some(ShaderType::U32),
            (Scalar::Uint, 2) => Some(ShaderType::Vec2U32),
            (Scalar::Uint, 3) => Some(ShaderType::Vec3U32),
            (Scalar::Uint, 4) => Some(ShaderType::Vec4U32),
            (Scalar::Float | Scalar::Int | Scalar::Uint, _) => None,
        }
    }

    pub fn wgsl(self) -> &'static str {
        match self {
            ShaderType::F32 => "f32",
            ShaderType::I32 => "i32",
            ShaderType::U32 => "u32",
            ShaderType::Vec2F32 => "vec2<f32>",
            ShaderType::Vec3F32 => "vec3<f32>",
            ShaderType::Vec4F32 => "vec4<f32>",
            ShaderType::Vec2I32 => "vec2<i32>",
            ShaderType::Vec3I32 => "vec3<i32>",
            ShaderType::Vec4I32 => "vec4<i32>",
            ShaderType::Vec2U32 => "vec2<u32>",
            ShaderType::Vec3U32 => "vec3<u32>",
            ShaderType::Vec4U32 => "vec4<u32>",
            ShaderType::Mat3F32 => "mat3x3<f32>",
            ShaderType::Mat4F32 => "mat4x4<f32>",
        }
    }

    pub fn glsl(self) -> &'static str {
        match self {
            ShaderType::F32 => "float",
            ShaderType::I32 => "int",
            ShaderType::U32 => "uint",
            ShaderType::Vec2F32 => "vec2",
            ShaderType::Vec3F32 => "vec3",
            ShaderType::Vec4F32 => "vec4",
            ShaderType::Vec2I32 => "ivec2",
            ShaderType::Vec3I32 => "ivec3",
            ShaderType::Vec4I32 => "ivec4",
            ShaderType::Vec2U32 => "uvec2",
            ShaderType::Vec3U32 => "uvec3",
            ShaderType::Vec4U32 => "uvec4",
            ShaderType::Mat3F32 => "mat3",
            ShaderType::Mat4F32 => "mat4",
        }
    }

    /// The ValueType of plain numbers it holds, and their format: what reflecting a shader
    /// declaring it finds.
    pub fn layout(self) -> (ValueType, Format) {
        match self {
            ShaderType::F32 => (ValueType::Number, Format::F32),
            ShaderType::I32 => (ValueType::Integer, Format::I32),
            ShaderType::U32 => (ValueType::Integer, Format::U32),
            ShaderType::Vec2F32 => (ValueType::Vector2, Format::F32),
            ShaderType::Vec3F32 => (ValueType::Vector3, Format::F32),
            ShaderType::Vec4F32 => (ValueType::Vector4, Format::F32),
            ShaderType::Vec2I32 => (ValueType::IntVector2, Format::I32),
            ShaderType::Vec3I32 => (ValueType::IntVector3, Format::I32),
            ShaderType::Vec4I32 => (ValueType::IntVector4, Format::I32),
            ShaderType::Vec2U32 => (ValueType::IntVector2, Format::U32),
            ShaderType::Vec3U32 => (ValueType::IntVector3, Format::U32),
            ShaderType::Vec4U32 => (ValueType::IntVector4, Format::U32),
            ShaderType::Mat3F32 => (ValueType::Matrix3, Format::F32),
            ShaderType::Mat4F32 => (ValueType::Matrix4, Format::F32),
        }
    }

    /// How many 32-bit components it holds.
    pub fn component_count(self) -> usize {
        match self {
            ShaderType::F32 | ShaderType::I32 | ShaderType::U32 => 1,
            ShaderType::Vec2F32 | ShaderType::Vec2I32 | ShaderType::Vec2U32 => 2,
            ShaderType::Vec3F32 | ShaderType::Vec3I32 | ShaderType::Vec3U32 => 3,
            ShaderType::Vec4F32 | ShaderType::Vec4I32 | ShaderType::Vec4U32 => 4,
            ShaderType::Mat3F32 => 9,
            ShaderType::Mat4F32 => 16,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use strum::IntoEnumIterator;

    /// Each type's layout is held in that type: the map from a ValueType and a format to its
    /// type, applied to the layout, comes back to the type.
    #[test]
    fn every_layout_is_held_in_its_own_type() {
        for shader_type in ShaderType::iter() {
            let (value_type, format) = shader_type.layout();
            assert_eq!(ShaderType::of(value_type, &format), Some(shader_type));
        }
    }
}
