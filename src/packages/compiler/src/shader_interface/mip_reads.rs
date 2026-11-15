//! Which textures a shader may read above mip level 0, and through which
//! samplers: only those need a mip chain (`240-Mipmaps Where Read.md`).

use naga::Handle;
use naga::ir::{Expression, Function, Literal, SampleLevel, Statement};
use std::collections::{BTreeMap, BTreeSet};

/// Global variables of a module, a texture or a sampler.
type Globals = BTreeSet<Handle<naga::GlobalVariable>>;

/// For each texture global, the sampler globals it is sampled with at a level
/// that may be above 0 - automatic, biased, by gradient, or explicit unless
/// the literal 0. Follows textures and samplers passed down to the functions
/// an entry point calls; one it can't trace to a global stands for every
/// texture or sampler of the module, so a texture never gets too few levels.
pub(crate) fn textures_sampled_above_level_zero(
    module: &naga::Module,
) -> BTreeMap<Handle<naga::GlobalVariable>, Globals> {
    let mut sampled = BTreeMap::new();
    for entry_point in &module.entry_points {
        visit_function(module, &entry_point.function, &[], &mut sampled);
    }
    sampled
}

/// `arguments[i]` is what the caller passed as the function's argument `i`,
/// traced to globals.
fn visit_function(
    module: &naga::Module,
    function: &Function,
    arguments: &[Globals],
    sampled: &mut BTreeMap<Handle<naga::GlobalVariable>, Globals>,
) {
    let trace = |expression: Handle<Expression>, wants_sampler: bool| -> Globals {
        match function.expressions[expression] {
            Expression::GlobalVariable(global) => BTreeSet::from([global]),
            Expression::FunctionArgument(index) => arguments
                .get(index as usize)
                .cloned()
                .unwrap_or_else(|| every_global(module, wants_sampler)),
            _ => every_global(module, wants_sampler),
        }
    };
    for (_, expression) in function.expressions.iter() {
        if let Expression::ImageSample {
            image,
            sampler,
            level,
            ..
        } = expression
            && may_read_above_level_zero(function, level)
        {
            let samplers = trace(*sampler, true);
            for texture in trace(*image, false) {
                sampled
                    .entry(texture)
                    .or_default()
                    .extend(samplers.iter().copied());
            }
        }
    }
    for_each_call(&function.body, &mut |callee, call_arguments| {
        // Only textures and samplers matter; any other argument traces to
        // nothing a sample reads.
        let traced: Vec<Globals> = call_arguments
            .iter()
            .map(|argument| match function.expressions[*argument] {
                Expression::GlobalVariable(global) => BTreeSet::from([global]),
                Expression::FunctionArgument(index) => {
                    arguments.get(index as usize).cloned().unwrap_or_default()
                }
                _ => BTreeSet::new(),
            })
            .collect();
        visit_function(module, &module.functions[callee], &traced, sampled);
    });
}

fn may_read_above_level_zero(function: &Function, level: &SampleLevel) -> bool {
    match level {
        SampleLevel::Zero => false,
        SampleLevel::Exact(level) => !is_literal_zero(function, *level),
        SampleLevel::Auto | SampleLevel::Bias(_) | SampleLevel::Gradient { .. } => true,
    }
}

/// naga keeps `textureSampleLevel(.., 0.0)` as `Exact` of the literal, not as
/// `SampleLevel::Zero`.
fn is_literal_zero(function: &Function, expression: Handle<Expression>) -> bool {
    match function.expressions[expression] {
        Expression::Literal(Literal::F32(value)) => value == 0.0,
        Expression::Literal(Literal::AbstractFloat(value)) => value == 0.0,
        Expression::Literal(Literal::I32(value)) => value == 0,
        Expression::Literal(Literal::U32(value)) => value == 0,
        Expression::Literal(Literal::AbstractInt(value)) => value == 0,
        Expression::ZeroValue(_) => true,
        _ => false,
    }
}

/// Every sampler global of `module`, or every texture one.
fn every_global(module: &naga::Module, samplers: bool) -> Globals {
    module
        .global_variables
        .iter()
        .filter(|(_, global)| match module.types[global.ty].inner {
            naga::ir::TypeInner::Sampler { .. } => samplers,
            naga::ir::TypeInner::Image { .. } => !samplers,
            _ => false,
        })
        .map(|(handle, _)| handle)
        .collect()
}

fn for_each_call(
    block: &naga::Block,
    callback: &mut impl FnMut(Handle<Function>, &[Handle<Expression>]),
) {
    for statement in block.iter() {
        match statement {
            Statement::Call {
                function,
                arguments,
                ..
            } => callback(*function, arguments),
            Statement::Block(inner) => for_each_call(inner, callback),
            Statement::If { accept, reject, .. } => {
                for_each_call(accept, callback);
                for_each_call(reject, callback);
            }
            Statement::Switch { cases, .. } => {
                for case in cases {
                    for_each_call(&case.body, callback);
                }
            }
            Statement::Loop {
                body, continuing, ..
            } => {
                for_each_call(body, callback);
                for_each_call(continuing, callback);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each texture's name with the names of the samplers it reads mips
    /// through.
    fn sampled_above_level_zero(module: &naga::Module) -> Vec<(String, Vec<String>)> {
        let name = |global: Handle<naga::GlobalVariable>| {
            module.global_variables[global]
                .name
                .clone()
                .expect("test globals are named")
        };
        textures_sampled_above_level_zero(module)
            .into_iter()
            .map(|(texture, samplers)| (name(texture), samplers.into_iter().map(name).collect()))
            .collect()
    }

    fn wgsl(body: &str) -> naga::Module {
        let code = format!(
            r"
@group(0) @binding(0) var t_a: texture_2d<f32>;
@group(0) @binding(1) var t_b: texture_2d<f32>;
@group(0) @binding(2) var s_a: sampler;
@group(0) @binding(3) var s_b: sampler;
{body}"
        );
        naga::front::wgsl::parse_str(&code).expect("test fixture should compile")
    }

    #[test]
    fn an_automatic_sample_reads_mips_through_its_sampler() {
        let module = wgsl(
            r"
@fragment fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    return textureSample(t_a, s_a, uv) + textureSampleLevel(t_b, s_b, uv, 0.0);
}",
        );
        assert_eq!(
            sampled_above_level_zero(&module),
            vec![("t_a".to_owned(), vec!["s_a".to_owned()])]
        );
    }

    #[test]
    fn a_computed_bias_or_gradient_level_may_be_above_zero() {
        let module = wgsl(
            r"
@fragment fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    let lod = uv.x * 4.0;
    return textureSampleLevel(t_a, s_a, uv, lod)
        + textureSampleBias(t_b, s_a, uv, 1.0)
        + textureSampleGrad(t_b, s_b, uv, vec2f(0.1), vec2f(0.1));
}",
        );
        assert_eq!(
            sampled_above_level_zero(&module),
            vec![
                ("t_a".to_owned(), vec!["s_a".to_owned()]),
                ("t_b".to_owned(), vec!["s_a".to_owned(), "s_b".to_owned()]),
            ]
        );
    }

    #[test]
    fn textures_passed_to_a_helper_trace_back_to_their_globals() {
        let module = wgsl(
            r"
fn sample_it(t: texture_2d<f32>, s: sampler, uv: vec2f) -> vec4f {
    return textureSample(t, s, uv);
}
@fragment fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    return sample_it(t_b, s_a, uv);
}",
        );
        assert_eq!(
            sampled_above_level_zero(&module),
            vec![("t_b".to_owned(), vec!["s_a".to_owned()])]
        );
    }

    #[test]
    fn a_glsl_texture_call_samples_automatically() {
        let module = glsl_utils::glsl_to_naga_module(
            r"#version 450
layout(set = 0, binding = 0) uniform texture2D t_a;
layout(set = 0, binding = 1) uniform sampler s_a;
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 color;
void main() {
    color = texture(sampler2D(t_a, s_a), uv) + textureLod(sampler2D(t_a, s_a), uv, 0.0);
}",
            naga::ShaderStage::Fragment,
            naga::FastHashMap::default(),
        )
        .expect("test fixture should compile");
        assert_eq!(
            sampled_above_level_zero(&module),
            vec![("t_a".to_owned(), vec!["s_a".to_owned()])]
        );
    }
}
