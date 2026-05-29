//! UBO field-offset introspection (reading layout from a parsed `naga::Module`)
//! and Variable -> GLSL type mapping. Generic over the shader source: any
//! UBO-emitting GLSL backend can reuse these helpers.

use variables::prelude::*;

#[derive(Debug)]
pub struct UboLayout {
    pub size: u32,
    pub offsets: Vec<u32>,
}

/// Extract the field offsets and total size of the `ubo_name` struct from a
/// parsed naga module. Returns a zero-sized layout if the struct isn't present.
pub fn ubo_layout(module: &naga::Module, ubo_name: &str) -> UboLayout {
    let mut offsets = vec![];
    let mut size: u32 = 0;

    for ty in module.types.iter() {
        if ty.1.name.as_deref() == Some(ubo_name)
            && let naga::ir::TypeInner::Struct { members, span } = &ty.1.inner
        {
            size = *span;
            for member in members {
                offsets.push(member.offset);
            }
        }
    }

    UboLayout { size, offsets }
}

/// Map a `Variable`'s data shape to its GLSL type name.
pub fn glsl_type(data: &VariableDataRef) -> &'static str {
    match data {
        VariableDataRef::Float(_) | VariableDataRef::Time(_) => "float",
        VariableDataRef::Int(_) | VariableDataRef::Enum(_) | VariableDataRef::FrameIndex(_) => {
            "int"
        }
        VariableDataRef::Bool(_) | VariableDataRef::Event(_) => "bool",
        VariableDataRef::Vec2(_) => "vec2",
        VariableDataRef::Vec4(_) | VariableDataRef::Color(_) | VariableDataRef::Date(_) => "vec4",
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
    }
}
