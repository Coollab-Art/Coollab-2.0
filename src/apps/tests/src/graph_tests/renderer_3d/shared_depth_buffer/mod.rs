//! `LoadOp::Load` on a depth attachment across two passes sharing one depth
//! buffer. Pass 1 draws a near yellow triangle in the middle, clearing depth to
//! 1.0; pass 2 draws a farther blue quad over the whole screen while *loading*
//! pass 1's depth and color instead of clearing - so the depth test rejects blue
//! where the triangle is nearer, and the triangle survives in front of a blue
//! background. See `128-Depth-Stencil Attachment.md`.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::{
    DtnInitialColorAttachment, DtnInitialDepthStencilAttachment, DtnMeshPass,
};
use compiler::ir::*;
use compiler::pin::*;
use runtime::operations::prelude::{DtyImageSize, IndexData};
use runtime::operations::wgpu;
use values::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let render_size = graph.add_node(DtnRenderSize);
    let near_triangle_pass = near_yellow_triangle(&mut graph, render_size)?;
    let far_quad_pass = far_blue_quad(&mut graph, render_size, &near_triangle_pass)?;

    graph.set_output(far_quad_pass.output_pin_named("color")?);
    Ok(Box::new(graph))
}

/// Clears depth and color, then draws a near triangle (z = 0.3).
fn near_yellow_triangle(
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
) -> Result<OutputPins> {
    let depth_stencil_attachment = {
        let mut attachment = DtnInitialDepthStencilAttachment::new(DEPTH_FORMAT);
        attachment.size.connect(render_size);
        graph.add_node(attachment)
    };

    let color_attachment = {
        let mut attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.0, 0.0, 0.0, 1.0))));
        graph.add_node(attachment)
    };

    let mut pass = DtnMeshPass::new(include_str!("./vertex.wgsl"), include_str!("./yellow.wgsl"))?;
    pass.label = Some("Near yellow triangle".into());
    pass.render_size.connect(render_size);
    pass.depth_stencil_state = Some(default_depth_stencil_state(DEPTH_FORMAT));
    pass.set_depth_stencil_attachment(depth_stencil_attachment);
    pass.add_color_target(
        "color",
        wgpu::TextureFormat::Rgba8Unorm.into(),
        color_attachment,
    )?;
    pass.add_baked_vertex_buffer(
        graph,
        &["position"],
        wgpu::VertexStepMode::Vertex,
        vec![
            0.0, 0.5, 0.3, //
            -0.5, -0.5, 0.3, //
            0.5, -0.5, 0.3, //
        ],
    )?;

    Ok(graph.add_node(pass))
}

/// Loads the previous pass's depth *and* color rather than clearing either, then
/// draws a full-screen quad behind the triangle (z = 0.6).
fn far_blue_quad(
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    previous_pass: &OutputPins,
) -> Result<OutputPins> {
    let depth_stencil_attachment = {
        let mut attachment = DtnDepthStencilAttachment::new();
        attachment
            .depth
            .connect(previous_pass.output_pin_named("depth")?)?;
        graph.add_node(attachment)
    };

    let color_attachment = {
        let mut attachment = DtnColorAttachment::new();
        attachment
            .image
            .connect(previous_pass.output_pin_named("color")?)?;
        graph.add_node(attachment)
    };

    let mut pass = DtnMeshPass::new(include_str!("./vertex.wgsl"), include_str!("./blue.wgsl"))?;
    pass.label = Some("Far blue quad".into());
    pass.render_size.connect(render_size);
    pass.depth_stencil_state = Some(default_depth_stencil_state(DEPTH_FORMAT));
    pass.set_depth_stencil_attachment(depth_stencil_attachment);
    pass.add_color_target(
        "color",
        wgpu::TextureFormat::Rgba8Unorm.into(),
        color_attachment,
    )?;
    pass.add_baked_vertex_buffer(
        graph,
        &["position"],
        wgpu::VertexStepMode::Vertex,
        vec![
            -1.0, -1.0, 0.6, //
            1.0, -1.0, 0.6, //
            1.0, 1.0, 0.6, //
            -1.0, 1.0, 0.6, //
        ],
    )?;
    pass.set_baked_indices(graph, IndexData::U32(vec![0, 1, 2, 0, 2, 3]));

    Ok(graph.add_node(pass))
}

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
