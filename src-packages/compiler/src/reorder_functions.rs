use crate::compile_isf::{find_matching_paren, is_word_char, skip_whitespace};
use crate::error::*;
use petgraph::graph::DiGraph;

/// `code` must have been stripped of all comments.
/// Reorders function definitions so that callees appear before callers,
/// and removes forward declarations (which become unnecessary after reordering).
/// Non-function code (globals, structs, preprocessor directives) is preserved
/// in its original position before the reordered functions.
/// We need to do this because naga doesn't support forward declarations: See `Function Reordering for Forward Declarations.md`
pub fn reorder_functions(code: &str) -> Result<String> {
    let segments = parse_segments(code);

    let functions: Vec<&FunctionDef> = segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Function(function) => Some(function),
            _ => None,
        })
        .collect();

    // Group overloads: functions with the same name form a single group,
    // preserving their original relative order within the group.
    // See `Function Reordering for Forward Declarations.md`
    let mut group_names: Vec<String> = Vec::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut name_to_group: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();

    for (index, function) in functions.iter().enumerate() {
        if let Some(&group_index) = name_to_group.get(function.name.as_str()) {
            groups[group_index].push(index);
        } else {
            let group_index = groups.len();
            name_to_group.insert(&function.name, group_index);
            group_names.push(function.name.clone());
            groups.push(vec![index]);
        }
    }

    // Build call graph between groups: edge from callee group to caller group
    let mut graph = DiGraph::<usize, ()>::new();
    let node_indices: Vec<_> = (0..groups.len()).map(|i| graph.add_node(i)).collect();

    for (caller_group_index, group) in groups.iter().enumerate() {
        for &function_index in group {
            for (callee_group_index, callee_name) in group_names.iter().enumerate() {
                if callee_group_index != caller_group_index
                    && contains_function_call(&functions[function_index].body, callee_name)
                {
                    graph.add_edge(
                        node_indices[callee_group_index],
                        node_indices[caller_group_index],
                        (),
                    );
                }
            }
        }
    }

    let sorted_group_indices = petgraph::algo::toposort(&graph, None).map_err(|cycle| {
        let cycle_group = graph[cycle.node_id()];
        format!(
            "Circular dependency involving function '{}'. \
             Mutually recursive functions are not supported",
            group_names[cycle_group]
        )
    })?;

    // Reassemble: all global segments first, then sorted function groups
    let mut result = String::with_capacity(code.len());

    for segment in &segments {
        if let Segment::Global(text) = segment {
            result.push_str(text);
        }
    }

    for &node_index in &sorted_group_indices {
        let group_index = graph[node_index];
        for &function_index in &groups[group_index] {
            result.push_str(&functions[function_index].full_text);
            if !result.ends_with('\n') {
                result.push('\n');
            }
        }
    }

    Ok(result)
}

enum Segment {
    Global(String),
    Function(FunctionDef),
    ForwardDeclaration,
}

struct FunctionDef {
    name: String,
    full_text: String,
    body: String,
}

/// Parse GLSL code into segments: global code, function definitions, and forward declarations.
/// Assumes comments have already been stripped.
fn parse_segments(code: &str) -> Vec<Segment> {
    let bytes = code.as_bytes();
    let mut segments: Vec<Segment> = Vec::new();
    let mut current_start = 0;
    let mut i = 0;

    while i < bytes.len() {
        // Skip preprocessor lines (they can contain parentheses that aren't function signatures)
        if bytes[i] == b'#' {
            i = skip_to_end_of_preprocessor_line(bytes, i);
            continue;
        }

        // At global scope, look for `(` which could be a function signature
        if bytes[i] == b'('
            && let Some(close_paren) = find_matching_paren(bytes, i)
        {
            let after = skip_whitespace(bytes, close_paren + 1);

            if after < bytes.len() && bytes[after] == b'{' {
                // Function definition: find name and start of return type
                if let Some((func_start, name)) = extract_function_name_and_start(bytes, i) {
                    let func_start = find_line_start(bytes, func_start);

                    // Flush preceding global text
                    flush_global(&mut segments, code, current_start, func_start);

                    // Find matching } by tracking brace depth
                    let body_end = find_matching_brace(bytes, after);

                    let full_text = &code[func_start..body_end];
                    let body = &code[after + 1..body_end - 1];

                    segments.push(Segment::Function(FunctionDef {
                        name: name.to_owned(),
                        full_text: full_text.to_owned(),
                        body: body.to_owned(),
                    }));

                    current_start = body_end;
                    i = body_end;
                    continue;
                }
            } else if after < bytes.len() && bytes[after] == b';' {
                // Possible forward declaration: check no `=` between start and `(`
                if let Some((decl_start, _name)) = extract_function_name_and_start(bytes, i) {
                    let decl_start = find_line_start(bytes, decl_start);
                    let region = &code[decl_start..i];
                    if !region.contains('=') {
                        // Forward declaration — remove it
                        flush_global(&mut segments, code, current_start, decl_start);
                        segments.push(Segment::ForwardDeclaration);
                        current_start = after + 1; // skip past the `;`
                        i = after + 1;
                        continue;
                    }
                }
            }

            // Not a function signature, skip past the closing paren
            i = close_paren + 1;
            continue;
        }

        i += 1;
    }

    // Flush remaining global text
    flush_global(&mut segments, code, current_start, bytes.len());

    segments
}

fn flush_global(segments: &mut Vec<Segment>, code: &str, start: usize, end: usize) {
    if end > start {
        let text = &code[start..end];
        if !text.trim().is_empty() {
            segments.push(Segment::Global(text.to_owned()));
        }
    }
}

/// Skip to the end of a preprocessor line, handling `\` line continuations.
fn skip_to_end_of_preprocessor_line(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            // Check if previous non-whitespace char was a backslash (line continuation)
            if i > 0 && bytes[i - 1] == b'\\' {
                i += 1;
                continue;
            }
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

/// Find the start of the line containing position `pos`.
fn find_line_start(bytes: &[u8], pos: usize) -> usize {
    let mut start = pos;
    while start > 0 && bytes[start - 1] != b'\n' {
        start -= 1;
    }
    start
}

/// Extract the function name and the start position of the return type,
/// given the position of the opening `(` of the parameter list.
/// Returns `None` if the pattern doesn't look like a function signature.
fn extract_function_name_and_start(bytes: &[u8], open_paren: usize) -> Option<(usize, String)> {
    // Skip whitespace before `(`
    let mut i = open_paren;
    if i == 0 {
        return None;
    }
    i -= 1;
    while i > 0 && bytes[i].is_ascii_whitespace() {
        i -= 1;
    }

    // Read the function name (identifier going backwards)
    if !is_word_char(bytes[i]) {
        return None;
    }
    let name_end = i + 1;
    while i > 0 && is_word_char(bytes[i - 1]) {
        i -= 1;
    }
    let name_start = i;
    let name = std::str::from_utf8(&bytes[name_start..name_end]).ok()?;

    // The function name shouldn't be a GLSL keyword that precedes parens in non-function contexts
    if matches!(
        name,
        "if" | "for" | "while" | "switch" | "return" | "layout"
    ) {
        return None;
    }

    // Now find the start of the return type: skip whitespace, then read identifier(s)
    if i == 0 {
        return None;
    }
    i -= 1;
    while i > 0 && bytes[i].is_ascii_whitespace() {
        i -= 1;
    }

    // Read the return type token (going backwards)
    if !is_word_char(bytes[i]) {
        return None;
    }
    while i > 0 && is_word_char(bytes[i - 1]) {
        i -= 1;
    }
    let return_type_start = i;

    Some((return_type_start, name.to_owned()))
}

/// Find the position just after the closing `}` that matches the `{` at `open_brace`.
fn find_matching_brace(bytes: &[u8], open_brace: usize) -> usize {
    debug_assert_eq!(bytes[open_brace], b'{');
    let mut depth = 1;
    let mut i = open_brace + 1;
    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    i
}

/// Check if `code` contains a function call to `name`: the keyword followed by `(` (with optional whitespace).
fn contains_function_call(code: &str, name: &str) -> bool {
    let keyword = name.as_bytes();
    let bytes = code.as_bytes();
    let mut i = 0;
    while i + keyword.len() <= bytes.len() {
        if &bytes[i..i + keyword.len()] == keyword {
            let before_ok = i == 0 || !is_word_char(bytes[i - 1]);
            let after_ok =
                i + keyword.len() == bytes.len() || !is_word_char(bytes[i + keyword.len()]);
            if before_ok && after_ok {
                let after = skip_whitespace(bytes, i + keyword.len());
                if after < bytes.len() && bytes[after] == b'(' {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_reordering() {
        let code = r"
struct Object {
    float distance;
};

void a() {
    b();
}

void b() {
    return;
}
";
        let result = reorder_functions(code).unwrap();
        let pos_b = result.find("void b()").unwrap();
        let pos_a = result.find("void a()").unwrap();
        assert!(pos_b < pos_a, "b should come before a:\n{result}");
    }

    #[test]
    fn forward_declaration_removed() {
        let code = r"
void b();

void a() {
    b();
}

void b() {
    return;
}
";
        let result = reorder_functions(code).unwrap();
        // Forward declaration "void b();" should be removed
        assert!(
            !result.contains("void b();"),
            "Forward declaration should be removed:\n{result}"
        );
        // But the definition should still be there
        assert!(
            result.contains("void b() {"),
            "Definition should remain:\n{result}"
        );
    }

    #[test]
    fn global_code_preserved() {
        let code = r"
#define PI 3.14

struct Foo {
    float x;
};

float g = 1.0;

void a() {
    b();
}

void b() {
    return;
}
";
        let result = reorder_functions(code).unwrap();
        assert!(
            result.contains("#define PI 3.14"),
            "Preprocessor preserved:\n{result}"
        );
        assert!(result.contains("struct Foo"), "Struct preserved:\n{result}");
        assert!(
            result.contains("float g = 1.0;"),
            "Global var preserved:\n{result}"
        );
    }

    #[test]
    fn already_correct_order() {
        let code = r"
void b() {
    return;
}

void a() {
    b();
}
";
        let result = reorder_functions(code).unwrap();
        let pos_b = result.find("void b()").unwrap();
        let pos_a = result.find("void a()").unwrap();
        assert!(pos_b < pos_a, "Order should be preserved:\n{result}");
    }

    #[test]
    fn one_line_function() {
        let code = r"
void a() { b(); }

void b() { return; }
";
        let result = reorder_functions(code).unwrap();
        let pos_b = result.find("void b()").unwrap();
        let pos_a = result.find("void a()").unwrap();
        assert!(pos_b < pos_a, "b should come before a:\n{result}");
    }

    #[test]
    fn circular_dependency_error() {
        let code = r"
void a() { b(); }

void b() { a(); }
";
        assert!(reorder_functions(code).is_err());
    }

    #[test]
    fn main_stays_last() {
        let code = r"
void main() {
    helper();
}

void helper() {
    return;
}
";
        let result = reorder_functions(code).unwrap();
        let pos_helper = result.find("void helper()").unwrap();
        let pos_main = result.find("void main()").unwrap();
        assert!(
            pos_helper < pos_main,
            "helper should come before main:\n{result}"
        );
    }

    #[test]
    fn variable_same_name_as_function_does_not_create_dependency() {
        // If `b` were detected as a call, `a` would depend on `b`, making `a()` call `b()`.
        // But `b` here is a variable, not a call. So there's no dependency, and no cycle.
        // We verify by adding a real call from b -> a, which would create a cycle if a also
        // "called" b (via the variable false positive).
        let code = r"
void a() {
    float b = 1.0;
}

void b() {
    a();
}
";
        // If `float b` were falsely detected as a call to b, we'd have a cycle: a->b->a.
        // Since it's not, only b->a exists, so this should succeed.
        assert!(reorder_functions(code).is_ok());
    }

    #[test]
    fn overloads_calling_each_other_do_not_create_cycle() {
        let code = r"
float dither(vec2 pos, float brightness) {
    return brightness;
}

vec3 dither(vec2 pos, vec3 color) {
    return color * dither(pos, 0.5);
}

vec4 dither(vec2 pos, vec4 color) {
    return vec4(color.rgb * dither(pos, 0.5), 1.0);
}

void main() {
    vec4 c = dither(vec2(0), vec4(1));
}
";
        let result = reorder_functions(code).unwrap();
        // All three overloads should appear before main
        let pos_first_dither = result.find("float dither").unwrap();
        let pos_main = result.find("void main()").unwrap();
        assert!(
            pos_first_dither < pos_main,
            "dither overloads should come before main:\n{result}"
        );
        // Original order of overloads should be preserved
        let pos_float = result.find("float dither").unwrap();
        let pos_vec3 = result.find("vec3 dither").unwrap();
        let pos_vec4 = result.find("vec4 dither").unwrap();
        assert!(
            pos_float < pos_vec3 && pos_vec3 < pos_vec4,
            "Overload order should be preserved:\n{result}"
        );
    }

    #[test]
    fn global_var_with_constructor_not_confused_for_forward_decl() {
        let code = r"
vec3 eye = vec3(0, 0, 0);

void main() {
    return;
}
";
        let result = reorder_functions(code).unwrap();
        assert!(
            result.contains("vec3 eye = vec3(0, 0, 0);"),
            "Global var with constructor should be preserved:\n{result}"
        );
    }
}
