//! `PrimitiveTopology::LineStrip` - the only test that touches
//! `primitive_state`. Four vertices trace a triangle outline; with the default
//! triangle topology the same buffer would fill a solid shape instead.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::TextureReads;
use compiler::gpu_helpers::{DtnInitialColorAttachment, DtnMeshPass};
use compiler::ir::*;
use runtime::operations::wgpu;
use slots::Encoding;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let vertices = vec![
        0.0f32, 0.5, 0.0, // top
        -0.5, -0.5, 0.0, // bottom left
        0.5, -0.5, 0.0, // bottom right
        0.0, 0.5, 0.0, // top again to close the loop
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
        pass.primitive_state.topology = wgpu::PrimitiveTopology::LineStrip;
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
    @location(0) position: vec3f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position, 1.0);
    return out;
}
";

const FRAGMENT_WGSL: &str = r"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0, 1.0, 1.0, 1.0); // White wireframe
}
";
