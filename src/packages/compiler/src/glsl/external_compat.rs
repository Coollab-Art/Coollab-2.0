//! Opt-in compatibility fixes applied ONLY to GLSL that comes from external
//! sources (ISF shaders downloaded from the internet, Shadertoy ports). Coollab-
//! authored GLSL nodes must NOT route through `apply_external_glsl_fixes`: the
//! strict naga errors are what helps the node author find their mistake.
//!
//! The pipeline order in `apply_external_glsl_fixes` is locked in by
//! `post-mortems/26-Early Comment Stripping.md` and must not be reshuffled
//! without revisiting that decision.

use super::source::*;
use crate::error::*;
use std::collections::HashMap;

/// Run the standard external-GLSL fix-up pipeline on `code`. Returns the
/// transformed source ready to feed into the rest of the compilation
/// pipeline (preamble assembly, naga). Stage matters: vertex shaders get
/// additional `gl_VertexID`/`gl_InstanceID` renames.
pub fn apply_external_glsl_fixes(code: &str, stage: ShaderStage) -> Result<String> {
    // Comment stripping MUST come first: byte-level transforms below use
    // `bytes[i] as char` which would re-encode non-ASCII bytes exponentially.
    // See `26-Early Comment Stripping.md`.
    let code = strip_glsl_comments(code);
    check_for_non_ascii(&code, stage)?;
    let code = strip_bare_uniforms(&code);
    let code = opengl_to_vulkan_compat(&code);
    let code = if stage == ShaderStage::Vertex {
        opengl_to_vulkan_compat_vertex(&code)
    } else {
        code
    };
    Ok(code)
}

/// `texture2D` and `texture2DRect` are OpenGL spellings; Vulkan GLSL uses `texture`.
pub fn opengl_to_vulkan_compat(code: &str) -> String {
    let code = replace_keyword(code, "texture2D", "texture");
    replace_keyword(&code, "texture2DRect", "texture")
}

/// Vertex-only renames: OpenGL's `gl_VertexID`/`gl_InstanceID` are spelled
/// `gl_VertexIndex`/`gl_InstanceIndex` in Vulkan GLSL.
pub fn opengl_to_vulkan_compat_vertex(code: &str) -> String {
    let code = replace_keyword(code, "gl_VertexID", "gl_VertexIndex");
    replace_keyword(&code, "gl_InstanceID", "gl_InstanceIndex")
}

/// Strip bare `uniform` variable declarations (e.g. `uniform vec4 MOUSE;`) by removing
/// the `uniform` keyword, turning them into plain global variables (zero-initialized by default in GLSL).
/// naga rejects bare uniforms without `layout(binding=X)`. ISF shaders sometimes declare them
/// but the official implementation never passes data to them, so they always stay at zero.
/// Does NOT strip uniform blocks (`uniform Name { ... };`).
/// Handles declarations split across multiple lines (e.g. `uniform vec4\n    MOUSE;`).
/// See `39-Bare Uniform Stripping.md`
pub fn strip_bare_uniforms(code: &str) -> String {
    let mut result = String::with_capacity(code.len());
    // When a `uniform` line doesn't end with `;`, we accumulate the original lines
    // and a joined version to decide later whether it's a bare uniform or a block.
    let mut pending_original_lines: Vec<&str> = Vec::new();
    let mut pending_joined = String::new();
    let mut pending_leading_whitespace = "";
    for (i, line) in code.lines().enumerate() {
        if i > 0 && pending_original_lines.is_empty() {
            result.push('\n');
        }
        let trimmed = line.trim();

        // If we're accumulating a multi-line uniform declaration, append this line
        if !pending_original_lines.is_empty() {
            pending_original_lines.push(line);
            pending_joined.push(' ');
            pending_joined.push_str(trimmed);
            if trimmed.contains('{') || trimmed.contains(';') {
                let is_block = pending_joined.contains('{');
                if is_block {
                    // It's a uniform block - emit original lines unchanged
                    for (j, original_line) in pending_original_lines.iter().enumerate() {
                        if j > 0 {
                            result.push('\n');
                        }
                        result.push_str(original_line);
                    }
                } else {
                    // Bare uniform complete - emit joined without the `uniform` keyword
                    let without_uniform = pending_joined
                        .strip_prefix("uniform")
                        .unwrap_or(&pending_joined);
                    result.push_str(pending_leading_whitespace);
                    result.push_str(without_uniform.trim_start());
                }
                pending_original_lines.clear();
                pending_joined.clear();
            }
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("uniform") {
            // Check word boundary: next char must not be alphanumeric/underscore
            let is_word_boundary = rest
                .chars()
                .next()
                .is_some_and(|c| !c.is_alphanumeric() && c != '_');
            if is_word_boundary && !rest.contains('{') {
                if trimmed.ends_with(';') {
                    // Single-line bare uniform - strip the keyword, preserve leading whitespace
                    let leading_whitespace = &line[..line.len() - line.trim_start().len()];
                    result.push_str(leading_whitespace);
                    result.push_str(rest.trim_start());
                    continue;
                }
                // Starts with `uniform` but no `;` yet - start accumulating
                pending_leading_whitespace = &line[..line.len() - line.trim_start().len()];
                pending_original_lines.push(line);
                pending_joined = trimmed.to_string();
                continue;
            }
        }
        result.push_str(line);
    }
    // If we still have a pending uniform at EOF (no `;` found), emit it unchanged
    for (j, original_line) in pending_original_lines.iter().enumerate() {
        if j > 0 {
            result.push('\n');
        }
        result.push_str(original_line);
    }
    if code.ends_with('\n') {
        result.push('\n');
    }
    result
}

/// Check if the GLSL contains varying declarations, either `varying` keyword (old GLSL)
/// or `in <type> <name>;` declarations (modern GLSL).
pub fn has_varying_declarations(code: &str) -> bool {
    if contains_keyword(code, "varying") {
        return true;
    }
    code.lines()
        .any(|line| parse_varying(line.trim()).is_some())
}

/// Returns the number of locations consumed by a GLSL matrix type.
/// `matCxR` = C columns, each consuming 1 location.
fn matrix_location_count(type_name: &str) -> Option<u32> {
    match type_name {
        "mat2" | "mat2x2" | "mat2x3" | "mat2x4" => Some(2),
        "mat3" | "mat3x3" | "mat3x2" | "mat3x4" => Some(3),
        "mat4" | "mat4x4" | "mat4x2" | "mat4x3" => Some(4),
        _ => None,
    }
}

/// Assigns explicit locations to all varying declarations (`in`/`out`).
/// Vulkan GLSL requires explicit `layout(location = N)` on all varyings (unlike OpenGL which auto-assigns).
/// prepend the location qualifier and advance the location counter by the right amount.
/// See `45-Matrix Varying Decomposition in naga.md`
/// Lines that already have a `layout(location` are left untouched.
/// Duplicate declarations (e.g. in both `#if`/`#else` branches) get the same locations.
pub fn assign_varying_locations(code: &str, start_location: u32) -> String {
    let mut result = String::with_capacity(code.len() * 2);
    let mut next_location = start_location;
    // Track already-assigned names so that duplicate declarations (e.g. in both #if branches)
    // get the same locations.
    let mut assigned: HashMap<String, u32> = HashMap::new(); // name -> location

    for line in code.lines() {
        let trimmed = line.trim();
        if let Some((qualifier, type_name, name, location_count)) = parse_varying(trimmed) {
            let location = *assigned.entry(name.clone()).or_insert_with(|| {
                let loc = next_location;
                next_location += location_count;
                loc
            });
            result.push_str(&format!(
                "layout(location = {location}) {qualifier} {type_name} {name};\n"
            ));
        } else {
            result.push_str(line);
            result.push('\n');
        }
    }

    result
}

/// Parse a varying declaration line like `in vec2 left_coord;`, `in vec2 foo[5];`, or `in mat2 bar;`.
/// Skips lines that already have a `layout(location` prefix.
/// Returns (qualifier, type_name, name_with_array_suffix, location_count).
fn parse_varying(trimmed_line: &str) -> Option<(&str, &str, String, u32)> {
    // Skip lines that already have explicit locations
    if trimmed_line.starts_with("layout(location") || trimmed_line.starts_with("layout (location") {
        return None;
    }
    let mut tokens = trimmed_line.split_whitespace();
    let qualifier = tokens.next()?;
    if qualifier != "in" && qualifier != "out" {
        return None;
    }
    let type_name = tokens.next()?;
    let rest: String = tokens.collect();
    let rest = rest.trim_end_matches(';').trim();
    if rest.is_empty() {
        return None;
    }

    // Check for array: name[N]
    if let Some(bracket_open) = rest.find('[') {
        let bracket_close = rest.find(']')?;
        if bracket_open >= bracket_close {
            return None;
        }
        let name = &rest[..bracket_open];
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        let count: u32 = rest[bracket_open + 1..bracket_close].trim().parse().ok()?;
        if count == 0 {
            return None;
        }
        // Full declaration including array suffix: "name[N]"
        let name_with_array = format!("{name}[{count}]");
        // Each array element consumes locations based on its element type
        let per_element = matrix_location_count(type_name).unwrap_or(1);
        return Some((qualifier, type_name, name_with_array, count * per_element));
    }

    // Scalar or matrix varying
    if !rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let location_count = matrix_location_count(type_name).unwrap_or(1);
    Some((qualifier, type_name, rest.to_owned(), location_count))
}

/// Flip the Y coordinate in all `func_name(sampler, coord)` calls by wrapping the
/// second argument with `_coollab_flip_y(coord)`. This handles both direct sampler
/// references and indirect usage through function parameters.
///
/// Calls with 3+ args (e.g. with LOD bias) get the same treatment on the second arg.
// TODO(ISF): same `bytes[i] as char` issue as replace_keyword.
pub fn flip_y_in_texture_calls(code: &str, func_name: &str) -> String {
    let bytes = code.as_bytes();
    let func_bytes = func_name.as_bytes();
    let mut result = String::with_capacity(code.len());
    let mut i = 0;

    while i < bytes.len() {
        if !there_is_keyword_at(bytes, i, func_bytes) {
            result.push(bytes[i] as char);
            i += 1;
            continue;
        }

        let after_func = i + func_bytes.len();
        let after_ws = skip_whitespace(bytes, after_func);

        if after_ws >= bytes.len() || bytes[after_ws] != b'(' {
            result.push_str(func_name);
            i = after_func;
            continue;
        }

        let open_paren = after_ws;
        let Some(close_paren) = find_matching_paren(bytes, open_paren) else {
            result.push_str(func_name);
            i = after_func;
            continue;
        };

        let inner = &code[open_paren + 1..close_paren];

        // Find the first top-level comma (separating sampler from coord)
        let Some(first_comma) = find_top_level_comma(inner.as_bytes()) else {
            // Single-arg call (shouldn't happen for texture, but copy as-is)
            result.push_str(&code[i..close_paren + 1]);
            i = close_paren + 1;
            continue;
        };

        let first_arg = &inner[..first_comma];
        let rest = &inner[first_comma + 1..];

        // Find the second top-level comma (separating coord from optional bias/extra args)
        let coord_and_rest = match find_top_level_comma(rest.as_bytes()) {
            Some(second_comma) => {
                let coord = rest[..second_comma].trim();
                let extra = &rest[second_comma..]; // includes the comma
                format!("_coollab_flip_y({coord}){extra}")
            }
            None => {
                let coord = rest.trim();
                format!("_coollab_flip_y({coord})")
            }
        };

        result.push_str(func_name);
        result.push('(');
        result.push_str(first_arg);
        result.push_str(", ");
        result.push_str(&coord_and_rest);
        result.push(')');
        i = close_paren + 1;
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_bare_uniforms_basic() {
        assert_eq!(strip_bare_uniforms("uniform vec4 MOUSE;"), "vec4 MOUSE;");
    }

    #[test]
    fn strip_bare_uniforms_with_precision() {
        assert_eq!(
            strip_bare_uniforms("uniform highp float x;"),
            "highp float x;"
        );
    }

    #[test]
    fn strip_bare_uniforms_ignores_blocks() {
        let code = "uniform MyBlock { vec4 x; };";
        assert_eq!(strip_bare_uniforms(code), code);
    }

    #[test]
    fn strip_bare_uniforms_preserves_non_uniform_lines() {
        let code = "vec4 col = vec4(1.0);";
        assert_eq!(strip_bare_uniforms(code), code);
    }

    #[test]
    fn strip_bare_uniforms_preserves_indentation() {
        assert_eq!(
            strip_bare_uniforms("    uniform int count;"),
            "    int count;"
        );
    }

    #[test]
    fn strip_bare_uniforms_mixed_code() {
        let code = "float x = 1.0;\nuniform vec4 MOUSE;\nvoid main() {}";
        let expected = "float x = 1.0;\nvec4 MOUSE;\nvoid main() {}";
        assert_eq!(strip_bare_uniforms(code), expected);
    }

    #[test]
    fn strip_bare_uniforms_multiline() {
        let code = "uniform vec4\n    MOUSE;";
        let expected = "vec4 MOUSE;";
        assert_eq!(strip_bare_uniforms(code), expected);
    }

    #[test]
    fn strip_bare_uniforms_multiline_block_unchanged() {
        let code = "uniform MyBlock\n{ vec4 x; };";
        assert_eq!(strip_bare_uniforms(code), code);
    }

    #[test]
    fn matrix_location_count_known_types() {
        assert_eq!(matrix_location_count("mat2"), Some(2));
        assert_eq!(matrix_location_count("mat2x4"), Some(2));
        assert_eq!(matrix_location_count("mat3"), Some(3));
        assert_eq!(matrix_location_count("mat3x2"), Some(3));
        assert_eq!(matrix_location_count("mat4"), Some(4));
        assert_eq!(matrix_location_count("mat4x3"), Some(4));
    }

    #[test]
    fn matrix_location_count_returns_none_for_non_matrix() {
        assert_eq!(matrix_location_count("vec3"), None);
        assert_eq!(matrix_location_count("float"), None);
        assert_eq!(matrix_location_count("mat5"), None);
    }

    #[test]
    fn parse_varying_recognises_in_vec2() {
        let parsed = parse_varying("in vec2 left_coord;").unwrap();
        let (qualifier, type_name, name, count) = parsed;
        assert_eq!(qualifier, "in");
        assert_eq!(type_name, "vec2");
        assert_eq!(name, "left_coord");
        assert_eq!(count, 1);
    }

    #[test]
    fn parse_varying_recognises_out_with_array() {
        let parsed = parse_varying("out vec3 foo[5];").unwrap();
        let (qualifier, type_name, name, _count) = parsed;
        assert_eq!(qualifier, "out");
        assert_eq!(type_name, "vec3");
        // The trailing `[5]` is kept on the name.
        assert!(name.contains("foo"));
    }

    #[test]
    fn parse_varying_matrix_consumes_multiple_locations() {
        let parsed = parse_varying("in mat2 m;").unwrap();
        let (_, _, _, count) = parsed;
        assert_eq!(count, 2);
        let parsed = parse_varying("in mat4 m;").unwrap();
        let (_, _, _, count) = parsed;
        assert_eq!(count, 4);
    }

    #[test]
    fn parse_varying_skips_already_located_lines() {
        assert!(parse_varying("layout(location = 0) in vec2 uv;").is_none());
        assert!(parse_varying("layout (location = 1) in vec2 uv;").is_none());
    }

    #[test]
    fn parse_varying_returns_none_for_non_varying_line() {
        assert!(parse_varying("void main() {}").is_none());
        assert!(parse_varying("uniform vec4 foo;").is_none());
    }

    #[test]
    fn assign_varying_locations_numbers_sequentially() {
        let input = "in vec2 a;\nin vec3 b;\nin vec4 c;\n";
        let output = assign_varying_locations(input, 0);
        assert!(output.contains("layout(location = 0) in vec2 a;"));
        assert!(output.contains("layout(location = 1) in vec3 b;"));
        assert!(output.contains("layout(location = 2) in vec4 c;"));
    }

    #[test]
    fn assign_varying_locations_dedupes_repeated_names() {
        // Same name in two branches should get the same location.
        let input = "in vec2 a;\nin vec2 a;\nin vec2 b;\n";
        let output = assign_varying_locations(input, 0);
        assert!(output.contains("layout(location = 0) in vec2 a;"));
        assert!(output.contains("layout(location = 1) in vec2 b;"));
    }

    #[test]
    fn assign_varying_locations_increments_by_matrix_size() {
        let input = "in mat2 m;\nin vec2 v;\n";
        let output = assign_varying_locations(input, 0);
        assert!(output.contains("layout(location = 0) in mat2 m;"));
        // m takes 2 locations, so v lands at 2.
        assert!(output.contains("layout(location = 2) in vec2 v;"));
    }

    #[test]
    fn has_varying_declarations_detects_in_keyword() {
        assert!(has_varying_declarations("in vec2 uv;"));
    }

    #[test]
    fn has_varying_declarations_detects_varying_keyword() {
        assert!(has_varying_declarations("varying vec2 uv;"));
    }

    #[test]
    fn has_varying_declarations_returns_false_for_no_varying() {
        assert!(!has_varying_declarations("uniform vec4 foo;"));
        assert!(!has_varying_declarations("void main() { }"));
    }
}
