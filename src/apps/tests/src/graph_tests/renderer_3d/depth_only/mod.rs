use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::{DtnDepthToImage, DtnInitialDepthStencilAttachment, DtnMeshPass};
use compiler::ir::*;
use runtime::operations::wgpu;

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Renders a cube into a depth texture with *no color attachments* (a depth-only
/// pass, like a shadow-map / depth-prepass), then visualizes the depth as
/// grayscale via `DtnDepthToImage` so it can be snapshot-tested.
pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // Single cube. Each vertex is [X, Y, Z] (depth-only, no normals needed).
    let vertices = vec![
        // Front face (+Z)
        -0.5, -0.5, 0.5, 0.5, -0.5, 0.5, 0.5, 0.5, 0.5, -0.5, 0.5, 0.5, // 0-3
        // Back face (-Z)
        0.5, -0.5, -0.5, -0.5, -0.5, -0.5, -0.5, 0.5, -0.5, 0.5, 0.5, -0.5, // 4-7
        // Right face (+X)
        0.5, -0.5, 0.5, 0.5, -0.5, -0.5, 0.5, 0.5, -0.5, 0.5, 0.5, 0.5, // 8-11
        // Left face (-X)
        -0.5, -0.5, -0.5, -0.5, -0.5, 0.5, -0.5, 0.5, 0.5, -0.5, 0.5, -0.5, // 12-15
        // Top face (+Y)
        -0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, -0.5, -0.5, 0.5, -0.5, // 16-19
        // Bottom face (-Y)
        -0.5, -0.5, -0.5, 0.5, -0.5, -0.5, 0.5, -0.5, 0.5, -0.5, -0.5, 0.5, // 20-23
    ];
    let indices = vec![
        0, 1, 2, 2, 3, 0, // Front
        4, 5, 6, 6, 7, 4, // Back
        8, 9, 10, 10, 11, 8, // Right
        12, 13, 14, 14, 15, 12, // Left
        16, 17, 18, 18, 19, 16, // Top
        20, 21, 22, 22, 23, 20, // Bottom
    ];

    let render_size = graph.add_node(DtnRenderSize);

    let depth_stencil_attachment = {
        let mut depth_stencil_attachment = DtnInitialDepthStencilAttachment::new(DEPTH_FORMAT);
        depth_stencil_attachment.size.connect(render_size);
        graph.add_node(depth_stencil_attachment)
    };

    // The pass under test: a depth attachment and no color attachments.
    let depth_pass = {
        let mut pass = DtnMeshPass::new(
            include_str!("./vertex.wgsl"),
            include_str!("./depth_fragment.wgsl"),
        )?;
        pass.label = Some("Depth-Only Pass".into());
        pass.render_size.connect(render_size);
        pass.depth_stencil_state = Some(default_depth_stencil_state(DEPTH_FORMAT));
        pass.set_depth_stencil_attachment(depth_stencil_attachment);
        pass.add_vertex_buffer(&["position"], wgpu::VertexStepMode::Vertex, vertices)?;
        pass.indices = Some(indices);
        graph.add_node(pass)
    };

    // Visualize the depth-only pass's depth output as grayscale for the snapshot.
    let depth_vis = {
        let mut depth_vis = DtnDepthToImage::new();
        depth_vis
            .depth
            .connect(depth_pass.output_pin_named("depth")?)?;
        graph.add_node(depth_vis)
    };
    graph.set_output(depth_vis);

    Ok(Box::new(graph))
}
