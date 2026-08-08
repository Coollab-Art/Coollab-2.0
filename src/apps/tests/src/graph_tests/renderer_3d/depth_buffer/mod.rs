use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::{DtnInitialColorAttachment, DtnInitialDepthStencilAttachment};
use compiler::ir::*;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // Cube mesh generator
    // Each vertex is structured as: [X, Y, Z,  Nx, Ny, Nz]
    // Where (X, Y, Z) is position and (Nx, Ny, Nz) is the surface normal.
    let mut vertices = vec![
        // Front face (+Z) -> Normal points straight forward
        -0.5, -0.5, 0.5, 0.0, 0.0, 1.0, // 0
        0.5, -0.5, 0.5, 0.0, 0.0, 1.0, // 1
        0.5, 0.5, 0.5, 0.0, 0.0, 1.0, // 2
        -0.5, 0.5, 0.5, 0.0, 0.0, 1.0, // 3
        // Back face (-Z) -> Normal points straight backward
        0.5, -0.5, -0.5, 0.0, 0.0, -1.0, // 4
        -0.5, -0.5, -0.5, 0.0, 0.0, -1.0, // 5
        -0.5, 0.5, -0.5, 0.0, 0.0, -1.0, // 6
        0.5, 0.5, -0.5, 0.0, 0.0, -1.0, // 7
        // Right face (+X) -> Normal points straight right
        0.5, -0.5, 0.5, 1.0, 0.0, 0.0, // 8
        0.5, -0.5, -0.5, 1.0, 0.0, 0.0, // 9
        0.5, 0.5, -0.5, 1.0, 0.0, 0.0, // 10
        0.5, 0.5, 0.5, 1.0, 0.0, 0.0, // 11
        // Left face (-X) -> Normal points straight left
        -0.5, -0.5, -0.5, -1.0, 0.0, 0.0, // 12
        -0.5, -0.5, 0.5, -1.0, 0.0, 0.0, // 13
        -0.5, 0.5, 0.5, -1.0, 0.0, 0.0, // 14
        -0.5, 0.5, -0.5, -1.0, 0.0, 0.0, // 15
        // Top face (+Y) -> Normal points straight up
        -0.5, 0.5, 0.5, 0.0, 1.0, 0.0, // 16
        0.5, 0.5, 0.5, 0.0, 1.0, 0.0, // 17
        0.5, 0.5, -0.5, 0.0, 1.0, 0.0, // 18
        -0.5, 0.5, -0.5, 0.0, 1.0, 0.0, // 19
        // Bottom face (-Y) -> Normal points straight down
        -0.5, -0.5, -0.5, 0.0, -1.0, 0.0, // 20
        0.5, -0.5, -0.5, 0.0, -1.0, 0.0, // 21
        0.5, -0.5, 0.5, 0.0, -1.0, 0.0, // 22
        -0.5, -0.5, 0.5, 0.0, -1.0, 0.0, // 23
    ];

    let mut indices = vec![
        0, 1, 2, 2, 3, 0, // Front face
        4, 5, 6, 6, 7, 4, // Back face
        8, 9, 10, 10, 11, 8, // Right face
        12, 13, 14, 14, 15, 12, // Left face
        16, 17, 18, 18, 19, 16, // Top face
        20, 21, 22, 22, 23, 20, // Bottom face
    ];

    let mut vertices2 = vertices.clone();
    for i in (0..vertices2.len()).step_by(6) {
        vertices2[i] += 0.5; // Offset X
        vertices2[i + 1] += 0.5; // Offset Y
        vertices2[i + 2] -= 0.5; // Offset Z (further away)
    }
    vertices.extend(vertices2);

    let mut indices2 = indices.clone();
    for idx in &mut indices2 {
        *idx += 24; // 24 vertices per cube
    }
    indices.extend(indices2);

    let vertex_buffer_layout = graph.add_node(DtnVertexBufferLayout::new(
        6 * 4, // array_stride: 6 floats (X,Y,Z, Nx,Ny,Nz) * 4 bytes each
        wgpu::VertexStepMode::Vertex,
        vec![
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
        ],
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
        include_str!("./fragment.wgsl"),
        ShaderStage::Fragment,
    ));

    let pipeline = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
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

    let color_attachment = {
        let mut color_attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        color_attachment.size.connect(render_size);
        color_attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.0, 0.0, 0.0, 0.0))));
        graph.add_node(color_attachment)
    };

    let render_pass = {
        let mut render_pass = DtnRenderPass::new();
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(render_size);
        render_pass.set_depth_stencil_attachment(depth_stencil_attachment);
        render_pass.add_color_attachment("color", color_attachment);
        render_pass.add_vertex_buffer(vertex_buffer);
        render_pass.set_index_buffer(index_buffer);
        render_pass
            .vertex_end
            .connect(graph.add_node(DtnConstant::new(UintValue(index_count))));
        graph.add_node(render_pass)
    };

    graph.set_output(render_pass.output_pin_named("color")?);
    Ok(Box::new(graph))
}
