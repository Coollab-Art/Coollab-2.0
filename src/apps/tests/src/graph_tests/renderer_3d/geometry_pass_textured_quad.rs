//! `bind_group_texture.rs` built through `DtnGeometryPass` instead of raw nodes -
//! same scene, so the two share a reference image and any pixel difference is a
//! bug in the composite. Guards three things the composite derives rather than
//! being told: the draw count of an *indexed* pass (6 indices over 4 vertices,
//! so a count taken from the vertex buffer would be wrong), interleaved
//! attributes packed into one buffer, and the texture/sampler bind group
//! reflected out of the fragment shader.

use crate::Result;
use crate::graph_tests::horizontal_pattern;
use compiler_backend::ir::*;
use compiler_frontend::{DtnGeometryPass, DtnInitialColorAttachment};
use runtime::operations::{
    prelude::{MipmapMode, SamplerFilter},
    wgpu,
};
use values::prelude::*;

const VERTEX_WGSL: &str = r"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
};
@vertex
fn main(
    @location(0) position: vec2f,
    @location(1) uv: vec2f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position, 0.0, 1.0);
    out.uv = uv;
    return out;
}
";

const FRAGMENT_WGSL: &str = r"
@group(0) @binding(0) var t_diffuse: texture_2d<f32>;
@group(0) @binding(1) var s_diffuse: sampler;

@fragment
fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    return textureSample(t_diffuse, s_diffuse, uv);
}
";

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // Position and UV interleaved in one buffer, the layout the node derives.
    let vertices = vec![
        -0.5f32, -0.5, 0.0, 1.0, // bottom left (pos, uv)
        0.5, -0.5, 1.0, 1.0, // bottom right
        -0.5, 0.5, 0.0, 0.0, // top left
        0.5, 0.5, 1.0, 0.0, // top right
    ];
    // Six indices over four vertices: the drawn count follows the indices.
    let indices = vec![0, 1, 2, 2, 1, 3];

    let image = {
        let mut load = DtnLoadImage::new();
        load.path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(horizontal_pattern()))));
        graph.add_node(load)
    };

    // Textured geometry can minify, so it wants the mip chain.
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

    let render_size = graph.add_node(DtnRenderSize);

    let color_attachment = {
        let mut color_attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        color_attachment.size.connect(render_size);
        color_attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(color_attachment)
    };

    let geometry_pass = {
        let mut pass = DtnGeometryPass::new(VERTEX_WGSL, FRAGMENT_WGSL)?;
        pass.render_size.connect(render_size);
        pass.add_color_target("color", wgpu::TextureFormat::Rgba8Unorm, color_attachment);
        pass.add_vertex_buffer(&["position", "uv"], wgpu::VertexStepMode::Vertex, vertices)?;
        pass.indices = Some(indices);
        pass.input_pin("t_diffuse")?.connect(image)?;
        pass.input_pin("s_diffuse")?.connect(sampler)?;
        graph.add_node(pass)
    };

    graph.set_output(geometry_pass.output_pin_named("color")?);

    Ok(Box::new(graph))
}
