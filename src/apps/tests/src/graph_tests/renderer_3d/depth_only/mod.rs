use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::{DtnDepthToImage, DtnInitialDepthStencilAttachment};
use compiler::ir::*;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::UintValue;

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

    let vertex_buffer_layout = graph.add_node(DtnVertexBufferLayout::new(
        3 * 4, // array_stride: 3 floats (X,Y,Z) * 4 bytes each
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }],
    ));
    let vertex_buffer = {
        let mut vertex_buffer = DtnVertexBuffer::new();
        vertex_buffer.data = vertices;
        graph.add_node(vertex_buffer)
    };
    let index_count = indices.len() as u32;
    let index_buffer = {
        let mut index_buffer = DtnIndexBuffer::new();
        index_buffer.data = indices;
        graph.add_node(index_buffer)
    };

    let vertex = graph.add_node(DtnShaderModule::wgsl(
        include_str!("./vertex.wgsl"),
        ShaderStage::Vertex,
    ));
    let fragment = graph.add_node(DtnShaderModule::wgsl(
        include_str!("./depth_fragment.wgsl"),
        ShaderStage::Fragment,
    ));

    // Depth-only pipeline: no color targets.
    let pipeline = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.depth_stencil_state = Some(default_depth_stencil_state(
            wgpu::TextureFormat::Depth32Float,
        ));
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        pipeline.add_vertex_buffer_layout(vertex_buffer_layout);
        graph.add_node(pipeline)
    };

    let render_size = graph.add_node(DtnRenderSize);

    let depth_stencil_attachment = {
        let mut depth_stencil_attachment =
            DtnInitialDepthStencilAttachment::new(wgpu::TextureFormat::Depth32Float);
        depth_stencil_attachment.size.connect(render_size);
        graph.add_node(depth_stencil_attachment)
    };

    // The pass under test: a depth attachment and no color attachments.
    let depth_pass = {
        let mut render_pass = DtnRenderPass::new();
        render_pass.label = Some("Depth-Only Pass".into());
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(render_size);
        render_pass.set_depth_stencil_attachment(depth_stencil_attachment);
        render_pass.add_vertex_buffer(vertex_buffer);
        render_pass.set_index_buffer(index_buffer);
        render_pass
            .vertex_end
            .connect(graph.add_node(DtnConstant::new(UintValue(index_count))));
        graph.add_node(render_pass)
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
