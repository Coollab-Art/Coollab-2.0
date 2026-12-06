//! A compute pass with the read-only half of the interface too: a sampled
//! texture, a sampler and a uniform-buffer field all reflected under
//! `ShaderStages::COMPUTE`, alongside the storage texture it writes, which the
//! pass gets a fresh target for.

use crate::Result;
use crate::graph_tests::load_horizontal_pattern;
use crate::graph_tests::one_invocation_per_pixel;
use compiler::gpu_helpers::TextureReads;
use compiler::gpu_helpers::{HirAllInOneComputePass, HirConstantSampler, NO_ANISOTROPY};
use compiler::hir_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::{MipmapMode, SamplerAddressModes, SamplerFilter};
use slots::prelude::*;
use slots::{AcceptedEncodings, Encoding};

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let render_size = graph.render_size();

    let image = load_horizontal_pattern(&mut graph);

    let sampler = graph.add_node(HirConstantSampler::new(
        SamplerFilter::Linear,
        MipmapMode::Linear,
        NO_ANISOTROPY,
        SamplerAddressModes::default(),
    ));

    let compute_pass = {
        let mut pass = HirAllInOneComputePass::new(
            COMPUTE_WGSL,
            TextureReads::All(AcceptedEncodings::only(Encoding::SRGB_STRAIGHT_IN_RANGE)),
            &[("inverted", Encoding::SRGB_STRAIGHT_IN_RANGE)],
        )?;
        pass.output_size()?.connect(render_size);
        one_invocation_per_pixel(&mut graph, &mut pass, render_size);
        pass.input_pin("t_source")?.connect(image)?;
        pass.input_pin("s_source")?.connect(sampler)?;
        // Fully inverted, so the reference can't be mistaken for the source.
        pass.input_pin("amount")?
            .connect(graph.add_node(HirConstant::new(NumberValue(1.0))))?;
        graph.add_node(pass)
    };

    graph.set_output(compute_pass.output_pin_named("inverted")?);

    Ok(Box::new(graph))
}

const COMPUTE_WGSL: &str = r"
struct Params { amount: f32 };
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var t_source: texture_2d<f32>;
@group(0) @binding(2) var s_source: sampler;
@group(1) @binding(0) var inverted: texture_storage_2d<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(inverted);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let uv = (vec2f(id.xy) + 0.5) / vec2f(size);
    let source = textureSampleLevel(t_source, s_source, uv, 0.0);
    let color = mix(source.rgb, 1.0 - source.rgb, params.amount);
    textureStore(inverted, id.xy, vec4f(color, source.a));
}
";
