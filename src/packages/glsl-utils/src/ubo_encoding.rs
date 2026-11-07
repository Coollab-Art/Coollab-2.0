//! How a `Value` is encoded as a uniform-block field: the [`ShaderType`] the
//! field is declared with, plus the preamble line needed when the shader body's
//! type differs from the stored one.

use runtime::operations::prelude::ShaderType;
use utils::Result;
use utils::internal_error;
use values::prelude::*;

pub struct UboEncoding {
    pub stored_as: ShaderType,
    /// `(glsl_type_seen_by_the_shader_body, expression_rebuilding_it)`, where
    /// `{name}` stands for the stored field's name. `None` when the body sees
    /// exactly `stored_as`. See `40-Bool Input Global Variable.md`.
    pub logical_override: Option<(&'static str, &'static str)>,
}

/// Errors for a CPU-only value (a string, a path), which has no GLSL encoding
/// at all.
pub fn ubo_encoding(value: &ValueRef) -> Result<UboEncoding> {
    let stored = |stored_as| UboEncoding {
        stored_as,
        logical_override: None,
    };
    Ok(match value {
        ValueRef::Float(_) | ValueRef::Time(_) => stored(ShaderType::Float),
        ValueRef::Int(_) | ValueRef::Enum(_) | ValueRef::FrameIndex(_) => stored(ShaderType::Int),
        ValueRef::Vec2(_) => stored(ShaderType::Vec2),
        ValueRef::Vec3(_) => stored(ShaderType::Vec3),
        ValueRef::Vec4(_) | ValueRef::Color(_) | ValueRef::Date(_) => stored(ShaderType::Vec4),
        ValueRef::ImageSize(_) | ValueRef::IVec2(_) => stored(ShaderType::IVec2),
        ValueRef::IVec3(_) => stored(ShaderType::IVec3),
        ValueRef::IVec4(_) => stored(ShaderType::IVec4),
        ValueRef::Mat3(_) => stored(ShaderType::Mat3),
        ValueRef::Mat4(_) => stored(ShaderType::Mat4),
        // GLSL forbids `bool` in a uniform block, so store a uint and rebuild.
        ValueRef::Bool(_) | ValueRef::Event(_) => UboEncoding {
            stored_as: ShaderType::Uint,
            logical_override: Some(("bool", "({name} != 0u)")),
        },
        ValueRef::String(_) | ValueRef::RichText(_) | ValueRef::Path(_) => {
            return Err(internal_error!(
                "a {} value is CPU-only and cannot be a uniform buffer field",
                value.variant_name()
            ));
        }
    })
}
