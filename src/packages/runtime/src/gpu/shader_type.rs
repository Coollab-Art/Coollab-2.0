//! The 32-bit type a shader holds a value in, of each encoding: the one map
//! a uniform field's GLSL, a storage array's WGSL, a buffer's elements and
//! the compiler's reflection read.

use slots::{
    BoolWidth, ColorStorage, DirectionStorage, Encoding, FloatWidth, IntWidth, NormalizedWidth,
    SignedNormalizedWidth, TimeEncoding,
};

/// A shader's type for one value, the meaning of its numbers aside (a
/// colour's space, an angle's unit).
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
    /// The type a shader holds a value of `encoding` in, `None` for an
    /// encoding no 32-bit shader type holds: a 64-bit or a 16-bit width, a
    /// text. A truth value is a `u32`, since a uniform block forbids `bool`;
    /// a colour without alpha a `vec4<f32>` whose alpha holds 1, as a
    /// texture's fourth channel does.
    pub fn of(encoding: &Encoding) -> Option<ShaderType> {
        use FloatWidth::F32;
        let float = |width: &FloatWidth, shader_type: ShaderType| match width {
            F32 => Some(shader_type),
            FloatWidth::F16 | FloatWidth::F64 => None,
        };
        let int = |width: &IntWidth, signed: ShaderType, unsigned: ShaderType| match width {
            IntWidth::I32 => Some(signed),
            IntWidth::U32 => Some(unsigned),
            IntWidth::I64 => None,
        };
        let seconds = |time: &TimeEncoding| match time {
            TimeEncoding::Seconds(width) => float(width, ShaderType::F32),
            TimeEncoding::NanosecondsI64 => None,
        };
        let truth = |width: &BoolWidth| match width {
            BoolWidth::U32 => Some(ShaderType::U32),
            BoolWidth::Native => None,
        };
        match encoding {
            Encoding::Number(width)
            | Encoding::Frequency(width)
            | Encoding::RelativeDepth(width)
            | Encoding::Angle { width, .. }
            | Encoding::Rotation2D { width, .. }
            | Encoding::Length { width, .. }
            | Encoding::SignedDistance(width) => float(width, ShaderType::F32),
            Encoding::Normalized(width) => match width {
                NormalizedWidth::F32 => Some(ShaderType::F32),
                NormalizedWidth::U8
                | NormalizedWidth::U16
                | NormalizedWidth::F16
                | NormalizedWidth::F64 => None,
            },
            Encoding::SignedNormalized(width) => match width {
                SignedNormalizedWidth::F32 => Some(ShaderType::F32),
                SignedNormalizedWidth::I8
                | SignedNormalizedWidth::I16
                | SignedNormalizedWidth::F16
                | SignedNormalizedWidth::F64 => None,
            },
            Encoding::TimePoint(time) | Encoding::Duration(time) => seconds(time),
            Encoding::Integer(width) => int(width, ShaderType::I32, ShaderType::U32),
            Encoding::Bool(width) | Encoding::Event(width) => truth(width),
            Encoding::Color { storage, .. } => match storage {
                ColorStorage::Float { width, .. } => float(width, ShaderType::Vec4F32),
                ColorStorage::U8 | ColorStorage::U16 => None,
            },
            Encoding::Radiance { width, .. } => float(width, ShaderType::Vec4F32),
            Encoding::Vector2(width)
            | Encoding::Direction2D(width)
            | Encoding::Position2D { width, .. }
            | Encoding::Displacement2D { width, .. }
            | Encoding::Size2D { width, .. } => float(width, ShaderType::Vec2F32),
            Encoding::Vector3(width)
            | Encoding::Position3D { width, .. }
            | Encoding::Displacement3D { width, .. } => float(width, ShaderType::Vec3F32),
            Encoding::Direction3D { storage, .. } => match storage {
                DirectionStorage::Float(width) => float(width, ShaderType::Vec3F32),
                DirectionStorage::Mapped(_) => None,
            },
            Encoding::Vector4(width) | Encoding::Rotation3D(width) => {
                float(width, ShaderType::Vec4F32)
            }
            Encoding::IntVector2(width) => int(width, ShaderType::Vec2I32, ShaderType::Vec2U32),
            Encoding::IntVector3(width) => int(width, ShaderType::Vec3I32, ShaderType::Vec3U32),
            Encoding::IntVector4(width) => int(width, ShaderType::Vec4I32, ShaderType::Vec4U32),
            Encoding::Matrix3(width) => float(width, ShaderType::Mat3F32),
            Encoding::Matrix4(width) => float(width, ShaderType::Mat4F32),
            // A depth is a texture's alone, read through a depth sampler.
            Encoding::Depth(_)
            | Encoding::Text
            | Encoding::RichText
            | Encoding::Path
            | Encoding::Enum
            | Encoding::ImageSize(_)
            | Encoding::Date
            | Encoding::ImageEncoding => None,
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

    /// The encoding of plain numbers it holds: what reflecting a shader
    /// declaring it finds.
    pub fn layout(self) -> Encoding {
        use FloatWidth::F32;
        match self {
            ShaderType::F32 => Encoding::Number(F32),
            ShaderType::I32 => Encoding::Integer(IntWidth::I32),
            ShaderType::U32 => Encoding::Integer(IntWidth::U32),
            ShaderType::Vec2F32 => Encoding::Vector2(F32),
            ShaderType::Vec3F32 => Encoding::Vector3(F32),
            ShaderType::Vec4F32 => Encoding::Vector4(F32),
            ShaderType::Vec2I32 => Encoding::IntVector2(IntWidth::I32),
            ShaderType::Vec3I32 => Encoding::IntVector3(IntWidth::I32),
            ShaderType::Vec4I32 => Encoding::IntVector4(IntWidth::I32),
            ShaderType::Vec2U32 => Encoding::IntVector2(IntWidth::U32),
            ShaderType::Vec3U32 => Encoding::IntVector3(IntWidth::U32),
            ShaderType::Vec4U32 => Encoding::IntVector4(IntWidth::U32),
            ShaderType::Mat3F32 => Encoding::Matrix3(F32),
            ShaderType::Mat4F32 => Encoding::Matrix4(F32),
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

    /// Each type's layout is held in that type: the map from an encoding to
    /// its type, applied to the layout, comes back to the type.
    #[test]
    fn every_layout_is_held_in_its_own_type() {
        for shader_type in ShaderType::iter() {
            assert_eq!(ShaderType::of(&shader_type.layout()), Some(shader_type));
        }
    }
}
