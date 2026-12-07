use super::calls::for_each_call;
use crate::wgsl_composer::PartNames;
use naga::{Expression, Function, Handle, Module, SwizzleComponent};
use std::collections::{HashMap, HashSet};
use utils::{Error, Result, user_error};

/// A call of a function input away from the point the function calling it is evaluated at
/// (`328-Regions.md`).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct CallElsewhere {
    /// The input called, as `inputs` names it.
    pub(crate) input: String,
    /// The function the call is written in, by its name in the module, where it has one.
    pub(crate) function: Option<String>,
}

/// Each call of one of `inputs` - a function of the module standing for a function input, by its
/// name - that `entry`, or a function it calls, makes away from the point `entry` is evaluated
/// at: with an argument that is not the point. `point_arguments` says which of `entry`'s
/// arguments is the point, none for one that is not (a particle's velocity); an argument passed on
/// unchanged, or its leading components (`position.xy`), stays the point in the function it is
/// passed to. Anything computed from it - a sum, a variable it was stored in - is elsewhere: what
/// is computed, never what it happens to equal.
pub(crate) fn calls_elsewhere(
    module: &Module,
    entry: Handle<Function>,
    point_arguments: &[bool],
    inputs: &HashMap<Handle<Function>, String>,
) -> Vec<CallElsewhere> {
    let mut found = Vec::new();
    let mut visited = HashSet::new();
    visit(
        module,
        entry,
        point_arguments.to_vec(),
        inputs,
        &mut visited,
        &mut found,
    );
    found
}

/// Errs on the first of `found`, calls in the code of `part`, of an input `declares` says
/// declares no `bounds`.
pub(crate) fn verify_calls_declared(
    found: Vec<CallElsewhere>,
    declares: impl Fn(&str) -> bool,
    part: &PartNames,
) -> Result<()> {
    for CallElsewhere { input, function } in found {
        if !declares(&input) {
            let written_in = (function.as_deref())
                .map(|function| part.written_name_of(function).unwrap_or(function));
            return Err(calls_elsewhere_error(&input, written_in));
        }
    }
    Ok(())
}

fn visit(
    module: &Module,
    handle: Handle<Function>,
    point_arguments: Vec<bool>,
    inputs: &HashMap<Handle<Function>, String>,
    visited: &mut HashSet<(Handle<Function>, Vec<bool>)>,
    found: &mut Vec<CallElsewhere>,
) {
    if !visited.insert((handle, point_arguments.clone())) {
        return;
    }
    let function = &module.functions[handle];
    let mut callees = Vec::new();
    for_each_call(&function.body, &mut |callee, arguments| {
        let passed: Vec<bool> = (arguments.iter())
            .map(|argument| is_the_point(function, *argument, &point_arguments))
            .collect();
        match inputs.get(&callee) {
            Some(input) => {
                let call = CallElsewhere {
                    input: input.clone(),
                    function: function.name.clone(),
                };
                let at_the_point = passed.iter().all(|is_the_point| *is_the_point);
                if !at_the_point && !found.contains(&call) {
                    found.push(call);
                }
            }
            None => callees.push((callee, passed)),
        }
    });
    for (callee, passed) in callees {
        visit(module, callee, passed, inputs, visited, found);
    }
}

/// Whether `expression` of `function` is the point, its arguments being the point as
/// `point_arguments` says.
fn is_the_point(
    function: &Function,
    expression: Handle<Expression>,
    point_arguments: &[bool],
) -> bool {
    match &function.expressions[expression] {
        Expression::FunctionArgument(index) => usize::try_from(*index)
            .ok()
            .and_then(|index| point_arguments.get(index))
            .is_some_and(|is_the_point| *is_the_point),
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
            pattern[..count] == leading[..count] && is_the_point(function, *vector, point_arguments)
        }
        _ => false,
    }
}

/// The error of code calling its function input `input` away from the point it is evaluated at,
/// in the function `function` where it is named, where the input declares no `bounds`.
fn calls_elsewhere_error(input: &str, function: Option<&str>) -> Error {
    let caller = match function {
        Some(function) => format!("`fn {function}`"),
        None => "the code".to_owned(),
    };
    user_error!(
        "{caller} calls the function input `{input}` away from the point it is evaluated at, but `{input}` declares no `bounds`"
    )
    .fix(format!(
        r#"declare how far from the point it calls it, in the scene's units, on the input `{input}`: `bounds: {{dilate: "{{your_input}} + {{footprint}}"}}`, an expression of its inputs holding one number and of `{{footprint}}`; `bounds: "same"` where what it computes is the point after all, which you vouch for; or `bounds: "unbounded"` where it calls it anywhere"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgsl_composer::{CodeEnvironment, WgslComposer};

    /// What `main`, in `wgsl`, calls of the input `image` away from its point, its arguments
    /// the point as `point_arguments` says.
    fn elsewhere(wgsl: &str, point_arguments: &[bool]) -> Vec<CallElsewhere> {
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
            .add_part(
                wgsl,
                &[("image".to_owned(), stub.into())],
                &CodeEnvironment::none(),
            )
            .unwrap();
        let main = part.function("main").unwrap().handle();
        let inputs = HashMap::from([(stub.handle(), "image".to_owned())]);
        calls_elsewhere(composer.module(), main, point_arguments, &inputs)
    }

    #[test]
    fn a_call_at_the_point_is_not_elsewhere() {
        let found = elsewhere(
            "fn main(p: vec2f) -> f32 { return image(p) * 2.0; }",
            &[true],
        );
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_call_at_a_moved_point_is_elsewhere() {
        let found = elsewhere(
            "fn main(p: vec2f) -> f32 { return image(p + vec2f(0.1, 0.0)); }",
            &[true],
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
            &[true],
        );
        assert!(at_the_point.is_empty(), "{at_the_point:?}");
        let moved = elsewhere(
            "fn helper(q: vec2f) -> f32 { return image(q); }\nfn main(p: vec2f) -> f32 { return helper(p) - helper(p * 2.0); }",
            &[true],
        );
        assert_eq!(moved.len(), 1);
        assert!(
            moved[0]
                .function
                .as_ref()
                .is_some_and(|function| function.contains("helper")),
            "{moved:?}"
        );
    }

    /// A particle's position read as its leading components is its point; its velocity is none.
    #[test]
    fn leading_components_of_the_point_are_the_point() {
        let found = elsewhere(
            "fn main(position: vec3f, velocity: vec3f) -> f32 { return image(position.xy); }",
            &[true, false],
        );
        assert!(found.is_empty(), "{found:?}");
        let found = elsewhere(
            "fn main(position: vec3f, velocity: vec3f) -> f32 { return image(velocity.xy) + image(position.yx); }",
            &[true, false],
        );
        assert_eq!(found.len(), 1);
    }
}
