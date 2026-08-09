use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::{
    DtnInitialColorAttachment, DtnInitialDepthStencilAttachment, DtnMeshPass,
};
use compiler::ir::*;
use runtime::operations::wgpu;
use values::prelude::*;

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Exercises `LoadOp::Load` on a depth attachment across two passes sharing one
/// depth buffer. Pass 1 draws a near yellow triangle in the middle (clearing
/// depth to 1.0); pass 2 draws a farther blue quad over the whole screen,
/// *loading* pass 1's depth+color instead of clearing. See `128-Depth-Stencil Attachment.md`.
pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // A near triangle in the middle (z = 0.3) and a farther full-screen quad
    // (z = 0.6); positions are already in clip space.
    let triangle_near = vec![
        0.0, 0.5, 0.3, //
        -0.5, -0.5, 0.3, //
        0.5, -0.5, 0.3, //
    ];
    let triangle_indices = vec![0, 1, 2];
    let quad_far = vec![
        -1.0, -1.0, 0.6, //
        1.0, -1.0, 0.6, //
        1.0, 1.0, 0.6, //
        -1.0, 1.0, 0.6, //
    ];
    let quad_indices = vec![0, 1, 2, 0, 2, 3];

    let render_size = graph.add_node(DtnRenderSize);

    // Pass 1: near yellow triangle, clearing depth (to 1.0) and color.
    let depth_stencil_attachment_1 = {
        let mut attachment = DtnInitialDepthStencilAttachment::new(DEPTH_FORMAT);
        attachment.size.connect(render_size);
        graph.add_node(attachment)
    };
    let color_attachment_1 = {
        let mut attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.0, 0.0, 0.0, 1.0))));
        graph.add_node(attachment)
    };

    let pass_1 = {
        let mut pass =
            DtnMeshPass::new(include_str!("./vertex.wgsl"), include_str!("./yellow.wgsl"))?;
        pass.label = Some("Near yellow triangle".into());
        pass.render_size.connect(render_size);
        pass.depth_stencil_state = Some(default_depth_stencil_state(DEPTH_FORMAT));
        pass.set_depth_stencil_attachment(depth_stencil_attachment_1);
        pass.add_color_target(
            "color",
            wgpu::TextureFormat::Rgba8Unorm.into(),
            color_attachment_1,
        )?;
        pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, triangle_near)?;
        pass.indices = Some(triangle_indices);
        graph.add_node(pass)
    };

    // Pass 2: farther blue quad over the whole screen, LOADING pass 1's depth and
    // color (no clear) - so the depth test rejects blue where the triangle is nearer.
    let depth_stencil_attachment_2 = {
        let mut depth_stencil_attachment_2 = DtnDepthStencilAttachment::new();
        depth_stencil_attachment_2
            .depth
            .connect(pass_1.output_pin_named("depth")?)?;
        graph.add_node(depth_stencil_attachment_2)
    };

    let color_attachment_2 = {
        let mut color_attachment_2 = DtnColorAttachment::new();
        color_attachment_2
            .image
            .connect(pass_1.output_pin_named("color")?)?;
        graph.add_node(color_attachment_2)
    };

    let pass_2 = {
        let mut pass =
            DtnMeshPass::new(include_str!("./vertex.wgsl"), include_str!("./blue.wgsl"))?;
        pass.label = Some("Far blue quad".into());
        pass.render_size.connect(render_size);
        pass.depth_stencil_state = Some(default_depth_stencil_state(DEPTH_FORMAT));
        pass.set_depth_stencil_attachment(depth_stencil_attachment_2);
        pass.add_color_target(
            "color",
            wgpu::TextureFormat::Rgba8Unorm.into(),
            color_attachment_2,
        )?;
        pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, quad_far)?;
        pass.indices = Some(quad_indices);
        graph.add_node(pass)
    };

    graph.set_output(pass_2.output_pin_named("color")?);
    Ok(Box::new(graph))
}
