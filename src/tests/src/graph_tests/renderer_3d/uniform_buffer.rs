//! Passes data from the CPU to the GPU via a uniform buffer, reached through
//! the pin the pass reflects for the `u_color` block field. Renders a magenta
//! triangle - the color comes from the uniform, so any other color means the
//! block never reached the shader.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::TextureReads;
use compiler::gpu_helpers::{DtnInitialColorAttachment, DtnMeshPass};
use compiler::ir::*;
use compiler::pin::InputPinGroup;
use runtime::operations::wgpu;
use slots::Encoding;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let vertices = vec![
        0.0f32, 0.5, // top
        -0.5, -0.5, // bottom left
        0.5, -0.5, // bottom right
    ];

    let render_size = graph.render_size();

    let color_attachment = {
        let mut attachment = DtnInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT)?;
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(attachment)
    };

    let mesh_pass = {
        let mut pass = DtnMeshPass::new(VERTEX_WGSL, FRAGMENT_WGSL, TextureReads::NONE)?;
        pass.add_color_target(
            "color",
            wgpu::TextureFormat::Rgba8Unorm.into(),
            color_attachment,
        )?;
        pass.add_baked_vertex_buffer(
            &mut graph,
            &["position"],
            wgpu::VertexStepMode::Vertex,
            vertices,
        )?;
        pass.input_pin("u_color")?
            .connect(graph.add_node(DtnConstant::new(Vector4Value([1.0, 0.0, 1.0, 1.0].into()))))?;
        graph.add_node(pass)
    };

    graph.set_output(mesh_pass.output_pin_named("color")?);

    Ok(Box::new(graph))
}

const VERTEX_WGSL: &str = r"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
};
@vertex
fn main(
    @location(0) position: vec2f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position, 0.0, 1.0);
    return out;
}
";

const FRAGMENT_WGSL: &str = r"
struct ColorBlock {
    u_color: vec4f,
}
@group(0) @binding(0) var<uniform> u_color_block: ColorBlock;

@fragment
fn main() -> @location(0) vec4f {
    return u_color_block.u_color;
}
";
