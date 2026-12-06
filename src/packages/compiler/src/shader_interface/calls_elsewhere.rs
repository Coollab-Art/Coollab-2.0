use super::calls::for_each_call;
use naga::{Expression, Function, Handle, Module, SwizzleComponent};
use std::collections::{HashMap, HashSet};
use utils::{Error, user_error};

/// A call of a function input away from the point the function calling it is evaluated at
/// (`328-Regions.md`).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct CallElsewhere {
    /// The input called, as `inputs` names it.
    pub(crate) input: String,
    /// The function the call is written in (its name in the module).
    pub(crate) function: String,
}

/// Each call of one of `inputs` - a function of the module standing for a function input, by its
/// name - that `entry`, or a function it calls, makes away from the point `entry` is evaluated
/// at: with an argument `i` that is not the point's part `i`. `point_parts` says which part of the
/// point each of `entry`'s arguments is, `None` for an argument that is none (a particle's
/// velocity); an argument passed on unchanged, or its leading components (`position.xy`), stays
/// that part in the function it is passed to. Anything computed from it - a sum, a variable it
/// was stored in - is elsewhere: what is computed, never what it happens to equal.
pub(crate) fn calls_elsewhere(
    module: &Module,
    entry: Handle<Function>,
    point_parts: &[Option<usize>],
    inputs: &HashMap<Handle<Function>, String>,
) -> Vec<CallElsewhere> {
    let mut found = Vec::new();
    let mut visited = HashSet::new();
    visit(
        module,
        entry,
        point_parts.to_vec(),
        inputs,
        &mut visited,
        &mut found,
    );
    found
}

fn visit(
    module: &Module,
    handle: Handle<Function>,
    point_parts: Vec<Option<usize>>,
    inputs: &HashMap<Handle<Function>, String>,
    visited: &mut HashSet<(Handle<Function>, Vec<Option<usize>>)>,
    found: &mut Vec<CallElsewhere>,
) {
    if !visited.insert((handle, point_parts.clone())) {
        return;
    }
    let function = &module.functions[handle];
    let mut callees = Vec::new();
    for_each_call(&function.body, &mut |callee, arguments| {
        let parts: Vec<Option<usize>> = (arguments.iter())
            .map(|argument| point_part(function, *argument, &point_parts))
            .collect();
        match inputs.get(&callee) {
            Some(input) => {
                let at_the_point =
                    (parts.iter().enumerate()).all(|(index, part)| *part == Some(index));
                let call = CallElsewhere {
                    input: input.clone(),
                    function: function.name.clone().unwrap_or_default(),
                };
                if !at_the_point && !found.contains(&call) {
                    found.push(call);
                }
            }
            None => callees.push((callee, parts)),
        }
    });
    for (callee, parts) in callees {
        visit(module, callee, parts, inputs, visited, found);
    }
}

/// Which part of the point `expression` of `function` is, its arguments being the parts
/// `point_parts` says.
fn point_part(
    function: &Function,
    expression: Handle<Expression>,
    point_parts: &[Option<usize>],
) -> Option<usize> {
    match &function.expressions[expression] {
        Expression::FunctionArgument(index) => point_parts
            .get(usize::try_from(*index).ok()?)
            .copied()
            .flatten(),
        Expression::Swizzle {
            size,
            vector,
            pattern,
        } => {
            let leading = [
                SwizzleComponent::X,
                SwizzleComponent::Y,
                SwizzleComponent::Z,
                SwizzleComponent::W,
            ];
            let count = *size as usize;
            (pattern[..count] == leading[..count])
                .then(|| point_part(function, *vector, point_parts))
                .flatten()
        }
        _ => None,
    }
}

/// The error of code calling its function input `input` away from the point it is evaluated at,
/// in `fn <function>`, where the input declares no `bounds`.
pub(crate) fn calls_elsewhere_error(input: &str, function: &str) -> Error {
    user_error!(
        "`fn {function}` calls the function input `{input}` away from the point it is evaluated at, but `{input}` declares no `bounds`"
    )
    .fix(format!(
        r#"declare how far from the point it calls it, in the scene's units, on the input `{input}`: `bounds: {{dilate: "{{reach}}"}}`, an expression of its Number inputs and `{{footprint}}`; or `bounds: "unbounded"` where it calls it anywhere"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgsl_composer::{CodeEnvironment, WgslComposer};

    /// What `main`, in `wgsl`, calls of the input `image` away from its point, its arguments
    /// the point's parts `point_parts` says.
    fn elsewhere(wgsl: &str, point_parts: &[Option<usize>]) -> Vec<CallElsewhere> {
        let mut composer = WgslComposer::new("").unwrap();
        let stub = composer
            .add_part(
                "fn stub(p: vec2f) -> f32 { return p.x; }",
                &[],
                &CodeEnvironment::none(),
            )
            .unwrap()
            .function("stub")
            .unwrap();
        let part = composer
            .add_part(wgsl, &[("image", stub.into())], &CodeEnvironment::none())
            .unwrap();
        let main = part.function("main").unwrap().handle();
        let inputs = HashMap::from([(stub.handle(), "image".to_owned())]);
        calls_elsewhere(composer.module(), main, point_parts, &inputs)
    }

    #[test]
    fn a_call_at_the_point_is_not_elsewhere() {
        let found = elsewhere(
            "fn main(p: vec2f) -> f32 { return image(p) * 2.0; }",
            &[Some(0)],
        );
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_call_at_a_moved_point_is_elsewhere() {
        let found = elsewhere(
            "fn main(p: vec2f) -> f32 { return image(p + vec2f(0.1, 0.0)); }",
            &[Some(0)],
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].input, "image");
    }

    /// The point passed on unchanged to a helper stays the point there; moved, the helper's call
    /// is elsewhere, located in the helper.
    #[test]
    fn a_call_through_a_helper_is_followed() {
        let at_the_point = elsewhere(
            "fn helper(q: vec2f) -> f32 { return image(q); }\nfn main(p: vec2f) -> f32 { return helper(p); }",
            &[Some(0)],
        );
        assert!(at_the_point.is_empty(), "{at_the_point:?}");
        let moved = elsewhere(
            "fn helper(q: vec2f) -> f32 { return image(q); }\nfn main(p: vec2f) -> f32 { return helper(p) - helper(p * 2.0); }",
            &[Some(0)],
        );
        assert_eq!(moved.len(), 1);
        assert!(moved[0].function.contains("helper"), "{moved:?}");
    }

    /// A particle's position read as its leading components is its point; its velocity is none.
    #[test]
    fn leading_components_of_the_point_are_the_point() {
        let found = elsewhere(
            "fn main(position: vec3f, velocity: vec3f) -> f32 { return image(position.xy); }",
            &[Some(0), None],
        );
        assert!(found.is_empty(), "{found:?}");
        let found = elsewhere(
            "fn main(position: vec3f, velocity: vec3f) -> f32 { return image(velocity.xy) + image(position.yx); }",
            &[Some(0), None],
        );
        assert_eq!(found.len(), 1);
    }
}
