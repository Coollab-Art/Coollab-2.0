use super::called_functions;
use naga::{Expression, Function, Handle, Module};

/// Whether `function`, or a function it calls, reads the global variable named `footprint` - the
/// footprint a ValueFunction is evaluated over (`function_shader`'s `FOOTPRINT_VARIABLE`, which
/// `footprint()` and `footprint_per_axis()` read): what filters a function at the footprint it is
/// read over. One that never reads it shows every detail at any footprint.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "no reader picks a level since the ISF reads its base level; kept for the Shadertoy rewrite, whose channels are mipmapped"
    )
)]
pub(crate) fn reads_footprint(
    module: &Module,
    function: Handle<Function>,
    footprint: &str,
) -> bool {
    std::iter::once(function)
        .chain(called_functions(module, &module.functions[function]))
        .any(|handle| {
            (module.functions[handle].expressions.iter()).any(|(_, expression)| {
                matches!(expression, Expression::GlobalVariable(global)
                    if module.global_variables[*global].name.as_deref() == Some(footprint))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_helpers::{FOOTPRINT_VARIABLE, footprint_wgsl};
    use crate::wgsl_composer::{CodeEnvironment, WgslComposer};

    /// Whether `main`, in `wgsl` composed after the footprint's prelude, reads it.
    fn main_reads_footprint(wgsl: &str) -> bool {
        let mut composer = WgslComposer::new(footprint_wgsl()).unwrap();
        let part = composer
            .add_part(wgsl, &[], &CodeEnvironment::none())
            .unwrap();
        let main = part.function("main").unwrap().handle();
        reads_footprint(composer.module(), main, FOOTPRINT_VARIABLE)
    }

    #[test]
    fn a_function_calling_footprint_reads_it() {
        assert!(main_reads_footprint(
            "fn main(p: vec2f) -> f32 { return smoothstep(0., footprint(), length(p) - 1.); }"
        ));
    }

    #[test]
    fn a_helper_reading_it_per_axis_reads_it_for_its_caller() {
        assert!(main_reads_footprint(
            "fn helper() -> vec2f { return footprint_per_axis(); }\nfn main(p: vec2f) -> f32 { return length(p + helper()); }"
        ));
    }

    #[test]
    fn a_function_never_calling_it_does_not() {
        assert!(!main_reads_footprint(
            "fn main(p: vec2f) -> f32 { return step(length(p), 1.); }"
        ));
    }
}
