//! The GLSL type name a UBO field is declared with, both directions:
//! [`glsl_type`] to emit it from a variable, [`data_type_of_glsl_type`] to read
//! it back. The two must stay in step - a type added to one and missed in the
//! other wires a field to a producer of the wrong type. The UBO byte layout is
//! computed by the backend (`compiler_backend::ir`), which must agree with the
//! field types declared here.

use runtime::operations::prelude::DataType;
use utils::Result;
use values::prelude::*;

pub fn glsl_type(value: &ValueRef) -> &'static str {
    match value {
        ValueRef::Float(_) | ValueRef::Time(_) => "float",
        ValueRef::Int(_) | ValueRef::Enum(_) | ValueRef::FrameIndex(_) => "int",
        ValueRef::Uint(_) => "uint",
        ValueRef::Bool(_) | ValueRef::Event(_) => "bool",
        ValueRef::Vec2(_) => "vec2",
        ValueRef::Vec3(_) => "vec3",
        ValueRef::ImageSize(_) => "ivec2",
        ValueRef::Vec4(_) | ValueRef::Color(_) | ValueRef::Date(_) => "vec4",
        ValueRef::IVec2(_) => "ivec2",
        ValueRef::IVec3(_) => "ivec3",
        ValueRef::IVec4(_) => "ivec4",
        ValueRef::UVec2(_) => "uvec2",
        ValueRef::UVec3(_) => "uvec3",
        ValueRef::UVec4(_) => "uvec4",
        ValueRef::Mat3(_) => "mat3",
        ValueRef::Mat4(_) => "mat4",
        // String/Path are CPU-only (text, a file path) and never become UBO
        // fields, so this is unreachable. Fail loud rather than silent: the
        // debug_assert catches it in tests, and the bogus type breaks shader
        // compilation (caught by the wgpu error scope) if it ever leaks to release.
        ValueRef::String(_) | ValueRef::Path(_) => {
            debug_assert!(false, "String/Path variables cannot be represented in GLSL");
            "_cpu_only_not_a_gpu_type"
        }
    }
}

/// The `DataType` a UBO field declared with this GLSL type reflects back as -
/// the inverse of `glsl_type`, and it must agree with the naga-type mapping in
/// `shader_interface::reflect`, which is what actually types the field's pin.
/// No `bool` arm on purpose: `ubo_type_override` declares a bool field as
/// `uint`, so a bool never reaches a UBO under its own GLSL name.
pub fn data_type_of_glsl_type(glsl_type: &str) -> Result<DataType> {
    Ok(match glsl_type {
        "float" => DataType::Float,
        "int" => DataType::Int,
        "uint" => DataType::Uint,
        "vec2" => DataType::Vec2,
        "vec3" => DataType::Vec3,
        "vec4" => DataType::Vec4,
        "ivec2" => DataType::IVec2,
        "ivec3" => DataType::IVec3,
        "ivec4" => DataType::IVec4,
        "uvec2" => DataType::UVec2,
        "uvec3" => DataType::UVec3,
        "uvec4" => DataType::UVec4,
        "mat3" => DataType::Mat3,
        "mat4" => DataType::Mat4,
        other => return Err(format!("'{other}' is not a supported UBO field type").into()),
    })
}

/// Returns `Some((glsl_type_in_ubo, glsl_conversion_code))` if the variable's
/// GLSL type differs from its UBO representation and needs a conversion.
/// `glsl_conversion_code` uses `{name}` as placeholder for the UBO field name.
pub fn ubo_type_override(value: &ValueRef) -> Option<(&'static str, &'static str)> {
    match value {
        ValueRef::Bool(_) | ValueRef::Event(_) => Some(("uint", "({name} != 0u)")),
        ValueRef::Float(_)
        | ValueRef::Int(_)
        | ValueRef::Uint(_)
        | ValueRef::Enum(_)
        | ValueRef::Vec2(_)
        | ValueRef::Vec3(_)
        | ValueRef::ImageSize(_)
        | ValueRef::Vec4(_)
        | ValueRef::IVec2(_)
        | ValueRef::IVec3(_)
        | ValueRef::IVec4(_)
        | ValueRef::UVec2(_)
        | ValueRef::UVec3(_)
        | ValueRef::UVec4(_)
        | ValueRef::Mat3(_)
        | ValueRef::Mat4(_)
        | ValueRef::Color(_)
        | ValueRef::Date(_)
        | ValueRef::Time(_)
        | ValueRef::FrameIndex(_) => None,
        // CPU-only, never a UBO field (see `glsl_type`).
        ValueRef::String(_) | ValueRef::Path(_) => {
            debug_assert!(
                false,
                "String/Path variables cannot be represented in a UBO"
            );
            None
        }
    }
}
