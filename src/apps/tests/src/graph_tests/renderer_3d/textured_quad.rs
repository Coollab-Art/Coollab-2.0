//! The only test where a **mesh pass samples a texture** - so the only one where
//! `DtnMeshPass::new` reflects a texture/sampler bind group *and* vertex
//! attributes out of the same shader pair.

use crate::Result;
use crate::graph_tests::horizontal_pattern;
use compiler::data_graph::*;
use compiler::gpu_helpers::{DtnInitialColorAttachment, DtnMeshPass};
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use runtime::operations::{
    prelude::{IndexData, MipmapMode, SamplerFilter},
    wgpu,
};
use values::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let vertices = vec![
        -0.5f32, -0.5, 0.0, 1.0, // bottom left (pos, uv)
        0.5, -0.5, 1.0, 1.0, // bottom right
        -0.5, 0.5, 0.0, 0.0, // top left
        0.5, 0.5, 1.0, 0.0, // top right
    ];
    let image = {
        let mut image = DtnLoadImage::new();
        image
            .path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(horizontal_pattern()))));
        graph.add_node(image)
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
        let mut attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(attachment)
    };

    let mesh_pass = {
        let mut pass = DtnMeshPass::new(VERTEX_WGSL, FRAGMENT_WGSL)?;
        pass.render_size.connect(render_size);
        pass.add_color_target(
            "color",
            wgpu::TextureFormat::Rgba8Unorm.into(),
            color_attachment,
        )?;
        pass.add_baked_vertex_buffer(
            &mut graph,
            &["position", "uv"],
            wgpu::VertexStepMode::Vertex,
            vertices,
        )?;
        // Six indices over four vertices: the drawn count follows the indices.
        pass.set_baked_indices(&mut graph, IndexData::U32(vec![0, 1, 2, 2, 1, 3]));
        pass.input_pin("t_diffuse")?.connect(image)?;
        pass.input_pin("s_diffuse")?.connect(sampler)?;
        graph.add_node(pass)
    };

    graph.set_output(mesh_pass.output_pin_named("color")?);

    Ok(Box::new(graph))
}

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
