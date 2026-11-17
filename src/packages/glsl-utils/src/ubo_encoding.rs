//! How a `Value` is encoded as a uniform-block field: the [`ShaderType`] the
//! field is declared with, plus the preamble line needed when the shader body's
//! type differs from the stored one.

use runtime::operations::prelude::ShaderType;
use slots::prelude::*;
use utils::Result;
use utils::internal_error;

pub struct UboEncoding {
    pub stored_as: ShaderType,
    /// `(glsl_type_seen_by_the_shader_body, expression_rebuilding_it)`, where
    /// `{name}` stands for the stored field's name. `None` when the body sees
    /// exactly `stored_as`. See `40-Bool Input Global Variable.md`.
    pub logical_override: Option<(&'static str, &'static str)>,
}

/// The encoding of a value of the type `value_type` describes. Errors for a
/// CPU-only value (a string, a path), which has no GLSL encoding at all.
pub fn ubo_encoding(value_type: &ValueMetadata) -> Result<UboEncoding> {
    let stored = |stored_as| UboEncoding {
        stored_as,
        logical_override: None,
    };
    Ok(match value_type {
        ValueMetadata::Number(_)
        | ValueMetadata::Time(_)
        | ValueMetadata::Normalized(_)
        | ValueMetadata::SignedNormalized(_)
        | ValueMetadata::Angle(_)
        | ValueMetadata::Phase(_)
        | ValueMetadata::Length(_)
        | ValueMetadata::Rotation2D(_)
        | ValueMetadata::Frequency(_)
        | ValueMetadata::Depth(_)
        | ValueMetadata::RelativeDepth(_)
        | ValueMetadata::TimePoint(_)
        | ValueMetadata::Duration(_) => stored(ShaderType::Float),
        ValueMetadata::Integer(_) | ValueMetadata::Enum(_) | ValueMetadata::FrameIndex(_) => {
            stored(ShaderType::Int)
        }
        ValueMetadata::Vector2(_)
        | ValueMetadata::Position2D(_)
        | ValueMetadata::Displacement2D(_)
        | ValueMetadata::Direction2D(_)
        | ValueMetadata::Size2D(_) => stored(ShaderType::Vec2),
        ValueMetadata::Vector3(_)
        | ValueMetadata::Position3D(_)
        | ValueMetadata::Direction3D(_) => stored(ShaderType::Vec3),
        ValueMetadata::Vector4(_)
        | ValueMetadata::Color(_)
        | ValueMetadata::SdrColor(_)
        | ValueMetadata::Date(_) => stored(ShaderType::Vec4),
        ValueMetadata::ImageSize(_) | ValueMetadata::IntVector2(_) => stored(ShaderType::IVec2),
        ValueMetadata::IntVector3(_) => stored(ShaderType::IVec3),
        ValueMetadata::IntVector4(_) => stored(ShaderType::IVec4),
        ValueMetadata::Matrix3(_) => stored(ShaderType::Mat3),
        ValueMetadata::Matrix4(_) => stored(ShaderType::Mat4),
        // GLSL forbids `bool` in a uniform block, so store a uint and rebuild.
        ValueMetadata::Bool(_) | ValueMetadata::Event(_) => UboEncoding {
            stored_as: ShaderType::Uint,
            logical_override: Some(("bool", "({name} != 0u)")),
        },
        ValueMetadata::Text(_) | ValueMetadata::RichText(_) | ValueMetadata::Path(_) => {
            return Err(internal_error!(
                "a {} value is CPU-only and cannot be a uniform buffer field",
                value_type.variant_name()
            ));
        }
    })
}
