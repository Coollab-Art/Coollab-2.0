use naga::{Block, Expression, Function, Handle, Literal, Module, Statement};
use std::collections::HashSet;

/// The names of the global textures `module`'s entry points can sample, load
/// or query, skipping a branch its constant condition rules out: an ISF pass's
/// module is compiled with its `PASSINDEX`, so `if (PASSINDEX == 1)` is folded
/// to a constant and only the branches of that pass count.
pub(super) fn textures_reached(module: &Module) -> HashSet<String> {
    let mut names = HashSet::new();
    let entry_points = (module.entry_points.iter()).map(|entry_point| &entry_point.function);
    visit_reached(module, entry_points, |function, _| {
        add_textures_of(module, function, &mut names);
    });
    names
}

/// The names of the functions `module`'s function `from` can call, directly or not, skipping a
/// branch its constant condition rules out, as [`textures_reached`] does.
pub(super) fn functions_reached(module: &Module, from: Handle<Function>) -> HashSet<String> {
    let mut names = HashSet::new();
    visit_reached(module, [&module.functions[from]], |function, handle| {
        if handle.is_some_and(|handle| handle != from)
            && let Some(name) = &function.name
        {
            names.insert(name.clone());
        }
    });
    names
}

/// Calls `visit` on each of `roots`, then once on each function of `module` they can call,
/// directly or not, with its handle, skipping a branch its constant condition rules out.
fn visit_reached<'m>(
    module: &'m Module,
    roots: impl IntoIterator<Item = &'m Function>,
    mut visit: impl FnMut(&'m Function, Option<Handle<Function>>),
) {
    let mut to_visit = Vec::new();
    for root in roots {
        visit(root, None);
        add_calls_reached(root, &root.body, &mut to_visit);
    }
    let mut visited = HashSet::new();
    while let Some(handle) = to_visit.pop() {
        if !visited.insert(handle) {
            continue;
        }
        let function = &module.functions[handle];
        visit(function, Some(handle));
        add_calls_reached(function, &function.body, &mut to_visit);
    }
}

/// Every global texture an image operation of `function` reads, reached or
/// not: only the calls are pruned, which is where an ISF reads an image
/// (`IMG_PIXEL` becomes a call of the image's sampling function).
fn add_textures_of(module: &Module, function: &Function, names: &mut HashSet<String>) {
    for (_, expression) in function.expressions.iter() {
        let image = match expression {
            Expression::ImageSample { image, .. }
            | Expression::ImageLoad { image, .. }
            | Expression::ImageQuery { image, .. } => *image,
            _ => continue,
        };
        // naga's GLSL frontend puts an expression for every global in every
        // function's arena, so only one an image operation uses counts.
        if let Expression::GlobalVariable(global) = function.expressions[image]
            && let Some(name) = &module.global_variables[global].name
        {
            names.insert(name.clone());
        }
    }
}

fn add_calls_reached(function: &Function, block: &Block, calls: &mut Vec<Handle<Function>>) {
    for statement in block.iter() {
        match statement {
            Statement::Block(inner) => add_calls_reached(function, inner, calls),
            Statement::If {
                condition,
                accept,
                reject,
            } => match function.expressions[*condition] {
                Expression::Literal(Literal::Bool(true)) => {
                    add_calls_reached(function, accept, calls);
                }
                Expression::Literal(Literal::Bool(false)) => {
                    add_calls_reached(function, reject, calls);
                }
                _ => {
                    add_calls_reached(function, accept, calls);
                    add_calls_reached(function, reject, calls);
                }
            },
            Statement::Switch { cases, .. } => {
                for case in cases {
                    add_calls_reached(function, &case.body, calls);
                }
            }
            Statement::Loop {
                body, continuing, ..
            } => {
                add_calls_reached(function, body, calls);
                add_calls_reached(function, continuing, calls);
            }
            Statement::Call {
                function: callee, ..
            } => calls.push(*callee),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shader_utils::glsl_to_naga_module;

    const SHADER: &str = r"
layout(set = 0, binding = 0) uniform texture2D first;
layout(set = 0, binding = 1) uniform texture2D second;
layout(set = 0, binding = 2) uniform sampler linear;
layout(location = 0) out vec4 color;
vec4 sample_first() { return texture(sampler2D(first, linear), vec2(0.)); }
vec4 sample_second() { return texture(sampler2D(second, linear), vec2(0.)); }
void main() {
    if (PASSINDEX == 0) {
        color = sample_first();
    } else if (PASSINDEX == 1) {
        color = sample_second();
    }
}
";

    fn reached_by_pass(pass_index: usize) -> HashSet<String> {
        let mut defines = naga::FastHashMap::default();
        defines.insert("PASSINDEX".to_owned(), pass_index.to_string());
        let module = glsl_to_naga_module(SHADER, naga::ShaderStage::Fragment, defines).unwrap();
        textures_reached(&module)
    }

    #[test]
    fn a_pass_reaches_only_its_own_branch() {
        let first_pass = reached_by_pass(0);
        assert!(first_pass.contains("first"));
        assert!(!first_pass.contains("second"));
        let second_pass = reached_by_pass(1);
        assert!(second_pass.contains("second"));
        assert!(!second_pass.contains("first"));
    }
}
