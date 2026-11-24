//! Alpha transparency on a color target (`BlendState::ALPHA_BLENDING`): a
//! semi-transparent magenta triangle over an opaque cyan one. Without blending
//! the overlap would be flat magenta instead of the blend of the two.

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
            wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            },
            color_attachment,
        )?;
        pass.add_baked_vertex_buffer(
            &mut graph,
            &["position", "color"],
            wgpu::VertexStepMode::Vertex,
            opaque_then_translucent_triangles(),
        )?;
        graph.add_node(pass)
    };

    graph.set_output(mesh_pass.output_pin_named("color")?);

    Ok(Box::new(graph))
}

/// Two overlapping triangles as `[X, Y,  R, G, B, A]` per vertex: an opaque cyan
/// one, then a 50%-alpha magenta one over it.
fn opaque_then_translucent_triangles() -> Vec<f32> {
    #[rustfmt::skip]
    let vertices = vec![
        // Cyan, opaque
        -0.5f32,  0.5,  0.0, 1.0, 1.0, 1.0,
        -0.5,    -0.5,  0.0, 1.0, 1.0, 1.0,
         0.5,    -0.5,  0.0, 1.0, 1.0, 1.0,
        // Magenta, 50% alpha, overlapping
        -0.3,  0.7,  1.0, 0.0, 1.0, 0.5,
        -0.3, -0.3,  1.0, 0.0, 1.0, 0.5,
         0.7, -0.3,  1.0, 0.0, 1.0, 0.5,
    ];
    vertices
}

const VERTEX_WGSL: &str = r"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) color: vec4f,
};
@vertex
fn main(
    @location(0) position: vec2f,
    @location(1) color: vec4f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position, 0.0, 1.0);
    out.color = color;
    return out;
}
";

const FRAGMENT_WGSL: &str = r"
@fragment
fn main(@location(0) color: vec4f) -> @location(0) vec4f {
    return color;
}
";
