//! Which textures a shader may read above mip level 0, and through which
//! samplers: only those need a mip chain (`240-Mipmaps Where Read.md`).

use naga::Handle;
use naga::ir::{Expression, Function, ImageQuery, Literal, SampleLevel, Statement, TypeInner};
use std::collections::{BTreeMap, BTreeSet};

/// A set of a module's texture globals, or of its sampler globals.
type Globals = BTreeSet<Handle<naga::GlobalVariable>>;

/// How a shader may read a texture's levels above 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LevelReads {
    /// Sampled through these samplers: the levels are read when a sampler's
    /// mode lets them through.
    Through(Globals),
    /// Read whatever the sampler: by a load or a query naming a level, or
    /// sampled through a sampler the reflection can't name.
    Always,
}

impl LevelReads {
    fn merge(&mut self, other: LevelReads) {
        match (&mut *self, other) {
            (LevelReads::Always, _) => {}
            (_, LevelReads::Always) => *self = LevelReads::Always,
            (LevelReads::Through(samplers), LevelReads::Through(more)) => samplers.extend(more),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GlobalKind {
    Texture,
    Sampler,
}

/// For each texture global a shader may read above level 0, how: sampled at
/// an automatic, biased, gradient or explicit level other than the literal 0,
/// loaded at a level other than the literal 0, or queried for its levels.
/// Follows textures and samplers passed down to the functions an entry point
/// calls; one it can't trace to a global stands for every texture or sampler
/// of the module, so a texture never gets too few levels.
pub(crate) fn textures_read_above_level_zero(
    module: &naga::Module,
) -> BTreeMap<Handle<naga::GlobalVariable>, LevelReads> {
    let mut walk = Walk {
        module,
        read: BTreeMap::new(),
        visited: Vec::new(),
    };
    for entry_point in &module.entry_points {
        walk.collect_level_reads(&entry_point.function, &[]);
    }
    walk.read
}

struct Walk<'a> {
    module: &'a naga::Module,
    read: BTreeMap<Handle<naga::GlobalVariable>, LevelReads>,
    /// Each function already walked with these arguments: a helper called
    /// from many places is walked once, not once per call path.
    visited: Vec<(Handle<Function>, Vec<Globals>)>,
}

impl Walk<'_> {
    /// `arguments[i]` is what the caller passed as the function's argument
    /// `i`, traced to globals.
    fn collect_level_reads(&mut self, function: &Function, arguments: &[Globals]) {
        let module = self.module;
        let trace = |expression, kind| trace(module, function, arguments, expression, kind);
        for (_, expression) in function.expressions.iter() {
            let (image, reads) = match expression {
                Expression::ImageSample {
                    image,
                    sampler,
                    level,
                    ..
                } if may_sample_above_level_zero(function, level) => (
                    image,
                    LevelReads::Through(trace(*sampler, GlobalKind::Sampler)),
                ),
                Expression::ImageLoad {
                    image,
                    level: Some(level),
                    ..
                }
                | Expression::ImageQuery {
                    image,
                    query: ImageQuery::Size { level: Some(level) },
                } if !is_literal_zero(function, *level) => (image, LevelReads::Always),
                Expression::ImageQuery {
                    image,
                    query: ImageQuery::NumLevels,
                } => (image, LevelReads::Always),
                _ => continue,
            };
            for texture in trace(*image, GlobalKind::Texture) {
                self.read
                    .entry(texture)
                    .or_insert(LevelReads::Through(BTreeSet::new()))
                    .merge(reads.clone());
            }
        }
        let mut calls = Vec::new();
        for_each_call(&function.body, &mut |callee, call_arguments| {
            calls.push((callee, call_arguments.to_vec()));
        });
        for (callee_handle, call_arguments) in calls {
            let callee = &module.functions[callee_handle];
            // A texture or sampler argument traced like an operand; any other
            // traces to nothing a read reaches.
            let traced: Vec<Globals> = call_arguments
                .iter()
                .zip(&callee.arguments)
                .map(
                    |(argument, parameter)| match kind_of(module, parameter.ty) {
                        Some(kind) => trace(*argument, kind),
                        None => BTreeSet::new(),
                    },
                )
                .collect();
            if self.visited.contains(&(callee_handle, traced.clone())) {
                continue;
            }
            self.visited.push((callee_handle, traced.clone()));
            self.collect_level_reads(callee, &traced);
        }
    }
}

/// The globals `expression` reads, of `kind`: every one of the module's when
/// it can't tell.
fn trace(
    module: &naga::Module,
    function: &Function,
    arguments: &[Globals],
    expression: Handle<Expression>,
    kind: GlobalKind,
) -> Globals {
    match function.expressions[expression] {
        Expression::GlobalVariable(global) => BTreeSet::from([global]),
        Expression::FunctionArgument(index) => arguments
            .get(index as usize)
            .cloned()
            .unwrap_or_else(|| every_global(module, kind)),
        _ => every_global(module, kind),
    }
}

fn kind_of(module: &naga::Module, ty: Handle<naga::Type>) -> Option<GlobalKind> {
    match module.types[ty].inner {
        TypeInner::Image { .. } => Some(GlobalKind::Texture),
        TypeInner::Sampler { .. } => Some(GlobalKind::Sampler),
        _ => None,
    }
}

fn may_sample_above_level_zero(function: &Function, level: &SampleLevel) -> bool {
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

fn every_global(module: &naga::Module, kind: GlobalKind) -> Globals {
    module
        .global_variables
        .iter()
        .filter(|(_, global)| kind_of(module, global.ty) == Some(kind))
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

    /// Each texture's name with the names of the samplers it reads its levels
    /// through, or `["always"]`.
    fn read_above_level_zero(module: &naga::Module) -> Vec<(String, Vec<String>)> {
        let name = |global: Handle<naga::GlobalVariable>| {
            module.global_variables[global]
                .name
                .clone()
                .expect("test globals are named")
        };
        textures_read_above_level_zero(module)
            .into_iter()
            .map(|(texture, reads)| {
                let samplers = match reads {
                    LevelReads::Through(samplers) => samplers.into_iter().map(name).collect(),
                    LevelReads::Always => vec!["always".to_owned()],
                };
                (name(texture), samplers)
            })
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
            read_above_level_zero(&module),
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
            read_above_level_zero(&module),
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
            read_above_level_zero(&module),
            vec![("t_b".to_owned(), vec!["s_a".to_owned()])]
        );
    }

    /// A load or a query naming a level reads the levels whatever the
    /// sampler; at level 0, it doesn't.
    #[test]
    fn a_load_or_a_query_of_a_level_reads_the_levels_without_a_sampler() {
        let module = wgsl(
            r"
@fragment fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    let lod = i32(uv.x * 4.0);
    let levels = f32(textureNumLevels(t_b));
    return textureLoad(t_a, vec2i(0), lod) + textureLoad(t_b, vec2i(0), 0) + vec4f(levels);
}",
        );
        assert_eq!(
            read_above_level_zero(&module),
            vec![
                ("t_a".to_owned(), vec!["always".to_owned()]),
                ("t_b".to_owned(), vec!["always".to_owned()]),
            ]
        );
    }

    #[test]
    fn a_glsl_texture_call_samples_automatically() {
        let module = shader_utils::glsl_to_naga_module(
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
            read_above_level_zero(&module),
            vec![("t_a".to_owned(), vec!["s_a".to_owned()])]
        );
    }
}
