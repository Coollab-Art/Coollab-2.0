//! UBO field-offset introspection (reading layout from a parsed `naga::Module`)
//! and Variable -> GLSL type mapping. Generic over the shader source: any
//! UBO-emitting GLSL backend can reuse these helpers.

use crate::error::*;
use variables::prelude::*;

#[derive(Debug)]
pub struct UboLayout {
    pub size: u32,
    pub offsets: Vec<u32>,
}

/// Errors when the `ubo_name` struct isn't present in the module.
pub fn ubo_layout(module: &naga::Module, ubo_name: &str) -> Result<UboLayout> {
    // The only caller invokes this after committing to emit uniforms, so an absent struct means the
    // GLSL -> naga translation dropped it: a compiler bug, not a legitimate empty case.
    for ty in module.types.iter() {
        if ty.1.name.as_deref() == Some(ubo_name)
            && let naga::ir::TypeInner::Struct { members, span } = &ty.1.inner
        {
            return Ok(UboLayout {
                size: *span,
                offsets: members.iter().map(|member| member.offset).collect(),
            });
        }
    }

    Err(format!("UBO struct '{ubo_name}' not found in the compiled shader module").into())
}

pub fn glsl_type(data: &VariableDataRef) -> &'static str {
    match data {
        VariableDataRef::Float(_) | VariableDataRef::Time(_) => "float",
        VariableDataRef::Int(_) | VariableDataRef::Enum(_) | VariableDataRef::FrameIndex(_) => {
            "int"
        }
        VariableDataRef::Bool(_) | VariableDataRef::Event(_) => "bool",
        VariableDataRef::Vec2(_) => "vec2",
        VariableDataRef::Vec4(_) | VariableDataRef::Color(_) | VariableDataRef::Date(_) => "vec4",
        // String/Path are CPU-only (text, a file path) and never become UBO
        // fields, so this is unreachable. Fail loud rather than silent: the
        // debug_assert catches it in tests, and the bogus type breaks shader
        // compilation (caught by the wgpu error scope) if it ever leaks to release.
        VariableDataRef::String(_) | VariableDataRef::Path(_) => {
            debug_assert!(false, "String/Path variables cannot be represented in GLSL");
            "_cpu_only_not_a_gpu_type"
        }
    }
}

/// Returns `Some((glsl_type_in_ubo, glsl_conversion_code))` if the variable's
/// GLSL type differs from its UBO representation and needs a conversion.
/// `glsl_conversion_code` uses `{name}` as placeholder for the UBO field name.
pub fn ubo_type_override(data: &VariableDataRef) -> Option<(&'static str, &'static str)> {
    match data {
        VariableDataRef::Bool(_) | VariableDataRef::Event(_) => Some(("uint", "({name} != 0u)")),
        VariableDataRef::Float(_)
        | VariableDataRef::Int(_)
        | VariableDataRef::Enum(_)
        | VariableDataRef::Vec2(_)
        | VariableDataRef::Vec4(_)
        | VariableDataRef::Color(_)
        | VariableDataRef::Date(_)
        | VariableDataRef::Time(_)
        | VariableDataRef::FrameIndex(_) => None,
        // CPU-only, never a UBO field (see `glsl_type`).
        VariableDataRef::String(_) | VariableDataRef::Path(_) => {
            debug_assert!(false, "String/Path variables cannot be represented in a UBO");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::glsl_to_naga_module;

    const UBO_NAME: &str = "_coollab_UniformBufferObject";

    fn compile(fragment_body: &str) -> naga::Module {
        let code = format!(
            r"#version 450
layout(set = 0, binding = 0) uniform {UBO_NAME} {{
    float foo;
    vec4 bar;
}} _coollab_ubo;

layout(location = 0) out vec4 fragColor;
void main() {{
{fragment_body}
}}
"
        );
        glsl_to_naga_module(
            &code,
            naga::ShaderStage::Fragment,
            naga::FastHashMap::default(),
        )
        .expect("GLSL should compile")
    }

    // `create_ubo_node` errors when the struct is absent. That is only safe because
    // naga keeps the UBO struct even when nothing references it - these tests pin
    // that contract, so a future naga upgrade that starts stripping unused UBOs
    // fails here instead of silently turning valid shaders into errors.
    #[test]
    fn ubo_struct_kept_when_fields_used() {
        let module = compile("    fragColor = _coollab_ubo.bar * _coollab_ubo.foo;");
        let layout = ubo_layout(&module, UBO_NAME).expect("struct present");
        assert!(layout.size > 0);
        assert_eq!(layout.offsets.len(), 2);
    }

    #[test]
    fn ubo_struct_kept_even_when_unused() {
        let module = compile("    fragColor = vec4(1.0);");
        let layout = ubo_layout(&module, UBO_NAME).expect("struct present even when unused");
        assert!(layout.size > 0);
        assert_eq!(layout.offsets.len(), 2);
    }

    #[test]
    fn errors_when_struct_absent() {
        let module = compile("    fragColor = vec4(1.0);");
        assert!(ubo_layout(&module, "_nonexistent_struct").is_err());
    }
}
