//! How a uniform-block field whose GLSL type differs from the one the shader
//! body reads is rebuilt.

use slots::Encoding;

/// `(glsl_type_seen_by_the_shader_body, expression_rebuilding_it)` for a field
/// of `encoding`, where `{name}` stands for the stored field's name; `None`
/// when the body sees the field as it is stored. GLSL forbids `bool` in a
/// uniform block, so a bool is stored as a `uint` (`Format::of_shader_value`). See
/// `40-Bool Input Global Variable.md`.
pub fn logical_override(encoding: &Encoding) -> Option<(&'static str, &'static str)> {
    match encoding {
        Encoding::Bool | Encoding::Event => {
            Some(("bool", "({name} != 0u)"))
        }
        _ => None,
    }
}
