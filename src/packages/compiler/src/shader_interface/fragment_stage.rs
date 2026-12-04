use super::called_functions;
use naga::{DerivativeAxis, DerivativeControl, Expression, Function, Handle, Module, SampleLevel};

/// Why a function needs the fragment stage: one use, located.
#[derive(Clone, Debug)]
pub(crate) struct FragmentStageUse {
    /// What the code wrote, as WGSL spells it: `dpdx`, `fwidth`, `textureSample`...
    pub(crate) what: &'static str,
    /// The function it is written in (its name in the module).
    pub(crate) function: String,
    /// Where in the source naga parsed that function from.
    pub(crate) span: naga::Span,
}

/// Every use making `function` need the fragment stage - a derivative, a sample choosing its
/// own mip level - in it and in the functions it calls; empty when it runs in any stage.
pub(crate) fn fragment_stage_uses(
    module: &Module,
    function: Handle<Function>,
) -> Vec<FragmentStageUse> {
    let reached =
        std::iter::once(function).chain(called_functions(module, &module.functions[function]));
    reached
        .flat_map(|handle| {
            let function = &module.functions[handle];
            (function.expressions.iter()).filter_map(move |(expression, kind)| {
                Some(FragmentStageUse {
                    what: fragment_stage_spelling(kind)?,
                    function: function.name.clone().unwrap_or_default(),
                    span: function.expressions.get_span(expression),
                })
            })
        })
        .collect()
}

/// How WGSL spells `expression`, when it needs the fragment stage.
fn fragment_stage_spelling(expression: &Expression) -> Option<&'static str> {
    match expression {
        Expression::Derivative { axis, ctrl, .. } => Some(match (axis, ctrl) {
            (DerivativeAxis::X, DerivativeControl::None) => "dpdx",
            (DerivativeAxis::X, DerivativeControl::Coarse) => "dpdxCoarse",
            (DerivativeAxis::X, DerivativeControl::Fine) => "dpdxFine",
            (DerivativeAxis::Y, DerivativeControl::None) => "dpdy",
            (DerivativeAxis::Y, DerivativeControl::Coarse) => "dpdyCoarse",
            (DerivativeAxis::Y, DerivativeControl::Fine) => "dpdyFine",
            (DerivativeAxis::Width, DerivativeControl::None) => "fwidth",
            (DerivativeAxis::Width, DerivativeControl::Coarse) => "fwidthCoarse",
            (DerivativeAxis::Width, DerivativeControl::Fine) => "fwidthFine",
        }),
        Expression::ImageSample {
            level, depth_ref, ..
        } => match (level, depth_ref) {
            (SampleLevel::Auto, None) => Some("textureSample"),
            (SampleLevel::Auto, Some(_)) => Some("textureSampleCompare"),
            (SampleLevel::Bias(_), _) => Some("textureSampleBias"),
            (SampleLevel::Zero | SampleLevel::Exact(_) | SampleLevel::Gradient { .. }, _) => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgsl_composer::{
        CodeEnvironment, SharedModuleResolver, StaticModules, WgslComposer,
    };

    const TEXTURE_PRELUDE: &str =
        "@group(0) @binding(0) var t: texture_2d<f32>;\n@group(0) @binding(1) var s: sampler;\n";

    /// What `main`, in `wgsl` composed after `prelude`, uses of the fragment stage.
    fn uses_of_main(
        prelude: &str,
        wgsl: &str,
        environment: &CodeEnvironment,
    ) -> Vec<FragmentStageUse> {
        let mut composer = WgslComposer::new(prelude).unwrap();
        let part = composer.add_part(wgsl, &[], environment).unwrap();
        fragment_stage_uses(composer.module(), part.function("main").unwrap().handle())
    }

    fn uses(prelude: &str, wgsl: &str) -> Vec<FragmentStageUse> {
        uses_of_main(prelude, wgsl, &CodeEnvironment::none())
    }

    #[test]
    fn a_derivative_needs_it() {
        let found = uses("", "fn main(x: f32) -> f32 { return dpdx(x); }");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].what, "dpdx");
        assert!(found[0].function.contains("main"), "{found:?}");
        assert!(found[0].span.is_defined());
    }

    #[test]
    fn a_derivative_in_a_helper_is_located_there() {
        let found = uses(
            "",
            "fn helper(x: f32) -> f32 { return fwidth(x) * 2.; }\nfn main(x: f32) -> f32 { return helper(x) + 1.; }",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].what, "fwidth");
        assert!(found[0].function.contains("helper"), "{found:?}");
    }

    #[test]
    fn a_sample_choosing_its_level_needs_it() {
        let found = uses(
            TEXTURE_PRELUDE,
            "fn main(uv: vec2f) -> vec4f { return textureSample(t, s, uv); }",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].what, "textureSample");
        let biased = uses(
            TEXTURE_PRELUDE,
            "fn main(uv: vec2f) -> vec4f { return textureSampleBias(t, s, uv, 1.); }",
        );
        assert_eq!(biased.len(), 1);
    }

    #[test]
    fn a_sample_at_a_given_level_runs_anywhere() {
        let found = uses(
            TEXTURE_PRELUDE,
            "fn main(uv: vec2f) -> vec4f { return textureSampleLevel(t, s, uv, 0.) + textureSampleGrad(t, s, uv, vec2f(1.), vec2f(1.)); }",
        );
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn arithmetic_runs_anywhere() {
        let found = uses(
            "",
            "fn helper(x: f32) -> f32 { return x * x; }\nfn main(x: f32) -> f32 { if x > 0. { return helper(x); } return sin(x); }",
        );
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_derivative_in_an_imported_module_needs_it() {
        let environment = CodeEnvironment::new(
            SharedModuleResolver::new(StaticModules(&[(
                "test::m",
                None,
                "fn helper(x: f32) -> f32 { return dpdy(x); }",
            )])),
            None,
        );
        let found = uses_of_main(
            "",
            "import test::m::helper;\nfn main(x: f32) -> f32 { return helper(x); }",
            &environment,
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].what, "dpdy");
    }
}
