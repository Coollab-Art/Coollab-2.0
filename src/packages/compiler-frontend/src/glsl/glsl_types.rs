//! Variable -> GLSL type mapping for UBO field emission. The UBO byte layout is
//! computed by the backend (`compiler_backend::ir`), which must agree with the
//! field types declared here.

use values::prelude::*;

pub fn glsl_type(value: &ValueRef) -> &'static str {
    match value {
        ValueRef::Float(_) | ValueRef::Time(_) => "float",
        ValueRef::Int(_) | ValueRef::Enum(_) | ValueRef::FrameIndex(_) => "int",
        ValueRef::Bool(_) | ValueRef::Event(_) => "bool",
        ValueRef::Vec2(_) => "vec2",
        ValueRef::ImageSize(_) => "ivec2",
        ValueRef::Vec4(_) | ValueRef::Color(_) | ValueRef::Date(_) => "vec4",
        // String/Path are CPU-only (text, a file path) and never become UBO
        // fields, so this is unreachable. Fail loud rather than silent: the
        // debug_assert catches it in tests, and the bogus type breaks shader
        // compilation (caught by the wgpu error scope) if it ever leaks to release.
        ValueRef::String(_) | ValueRef::Path(_) | ValueRef::RichText(_) => {
            debug_assert!(false, "String/Path/RichText variables cannot be represented in GLSL");
            "_cpu_only_not_a_gpu_type"
        }
    }
}

/// Returns `Some((glsl_type_in_ubo, glsl_conversion_code))` if the variable's
/// GLSL type differs from its UBO representation and needs a conversion.
/// `glsl_conversion_code` uses `{name}` as placeholder for the UBO field name.
pub fn ubo_type_override(value: &ValueRef) -> Option<(&'static str, &'static str)> {
    match value {
        ValueRef::Bool(_) | ValueRef::Event(_) => Some(("uint", "({name} != 0u)")),
        ValueRef::Float(_)
        | ValueRef::Int(_)
        | ValueRef::Enum(_)
        | ValueRef::Vec2(_)
        | ValueRef::ImageSize(_)
        | ValueRef::Vec4(_)
        | ValueRef::Color(_)
        | ValueRef::Date(_)
        | ValueRef::Time(_)
        | ValueRef::FrameIndex(_) => None,
        // CPU-only, never a UBO field (see `glsl_type`).
        ValueRef::String(_) | ValueRef::Path(_) | ValueRef::RichText(_) => {
            debug_assert!(
                false,
                "String/Path/RichText variables cannot be represented in a UBO"
            );
            None
        }
    }
}
