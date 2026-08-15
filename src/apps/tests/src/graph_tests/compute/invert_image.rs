//! A compute pass with the read-only half of the interface too: a sampled
//! texture, a sampler and a uniform-buffer field all reflected under
//! `ShaderStages::COMPUTE`, alongside the storage group the pass builds itself.

use crate::Result;
use crate::graph_tests::horizontal_pattern;
use compiler::data_graph::*;
use compiler::gpu_helpers::DtnAllInOneComputePass;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use runtime::operations::prelude::{ImageSizeComponent, MipmapMode, SamplerFilter};
use values::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let render_size = graph.add_node(DtnRenderSize);

    let image = {
        let mut image = DtnLoadImage::new();
        image
            .path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(horizontal_pattern()))));
        graph.add_node(image)
    };

    let sampler = {
        let mut sampler = DtnSampler::new();
        let linear = graph.add_node(DtnConstant::new(SamplerFilter::Linear));
        sampler.magnification.connect(linear);
        sampler.minification.connect(linear);
        sampler
            .mipmap_mode
            .connect(graph.add_node(DtnConstant::new(MipmapMode::Linear)));
        graph.add_node(sampler)
    };

    let dimension = |graph: &mut DataGraph, component| {
        let mut extract = DtnImageSizeComponent::new(component);
        extract.size.connect(render_size);
        graph.add_node(extract)
    };
    let width = dimension(&mut graph, ImageSizeComponent::Width);
    let height = dimension(&mut graph, ImageSizeComponent::Height);

    let compute_pass = {
        let mut pass = DtnAllInOneComputePass::new(COMPUTE_WGSL)?;
        pass.output_size.connect(render_size);
        pass.invocation_count_x.connect(width);
        pass.set_invocation_count_y(height);
        pass.input_pin("t_source")?.connect(image)?;
        pass.input_pin("s_source")?.connect(sampler)?;
        // Fully inverted, so the reference can't be mistaken for the source.
        pass.input_pin("amount")?
            .connect(graph.add_node(DtnConstant::new(FloatValue(1.0))))?;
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
