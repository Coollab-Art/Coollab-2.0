use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::{DtnInitialColorAttachment, DtnInitialDepthStencilAttachment};
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

/// Exercises `LoadOp::Load` on a depth attachment across two passes sharing one
/// depth buffer. Pass 1 draws a near yellow triangle in the middle (clearing
/// depth to 1.0); pass 2 draws a farther blue quad over the whole screen,
/// *loading* pass 1's depth+color instead of clearing. See `128-Depth-Stencil Attachment.md`.
pub fn test() -> Result<Ir> {
    let mut graph = IrGraph::new();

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

    let vertex_buffer_layout = graph.add_node(DtnVertexBufferLayout::new(
        3 * 4, // array_stride: 3 floats (X, Y, Z) * 4 bytes each
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }],
    ));

    let vertex = graph.add_node(DtnShaderModule::wgsl(
        include_str!("./vertex.wgsl"),
        ShaderStage::Vertex,
    ));

    let make_pipeline = |graph: &mut IrGraph, fragment_src: &str| {
        let fragment = graph.add_node(DtnShaderModule::wgsl(fragment_src, ShaderStage::Fragment));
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
    let pipeline_yellow = make_pipeline(&mut graph, include_str!("./yellow.wgsl"));
    let pipeline_blue = make_pipeline(&mut graph, include_str!("./blue.wgsl"));

    let render_size = graph.add_node(DtnRenderSize);

    // Pass 1: near yellow triangle, clearing depth (to 1.0) and color.
    let vertex_buffer_yellow = {
        let mut vertex_buffer_yellow = DtnVertexBuffer::new();
        vertex_buffer_yellow.data = triangle_near;
        graph.add_node(vertex_buffer_yellow)
    };
    let triangle_index_count = triangle_indices.len() as u32;
    let index_buffer_yellow = {
        let mut index_buffer_yellow = DtnIndexBuffer::new();
        index_buffer_yellow.data = triangle_indices;
        graph.add_node(index_buffer_yellow)
    };

    let depth_stencil_attachment_1 = {
        let mut depth_stencil_attachment_1 =
            DtnInitialDepthStencilAttachment::new(wgpu::TextureFormat::Depth32Float);
        depth_stencil_attachment_1.size.connect(render_size);
        graph.add_node(depth_stencil_attachment_1)?
    };
    let color_attachment_1 = {
        let mut color_attachment_1 =
            DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        color_attachment_1.size.connect(render_size);
        color_attachment_1
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.0, 0.0, 0.0, 1.0))));
        graph.add_node(color_attachment_1)?
    };

    let pass_1 = {
        let mut pass_1 = DtnRenderPass::new();
        pass_1.label = Some("Near yellow triangle".into());
        pass_1.pipeline.connect(pipeline_yellow);
        pass_1.render_size.connect(render_size);
        pass_1.set_depth_stencil_attachment(depth_stencil_attachment_1);
        pass_1.add_color_attachment("color", color_attachment_1);
        pass_1.add_vertex_buffer(vertex_buffer_yellow);
        pass_1.set_index_buffer(index_buffer_yellow);
        pass_1
            .vertex_end
            .connect(graph.add_node(DtnConstant::new(UintValue(triangle_index_count))));
        graph.add_node(pass_1)
    };

    // Pass 2: farther blue quad over the whole screen, LOADING pass 1's depth and
    // color (no clear) - so the depth test rejects blue where the triangle is nearer.
    let vertex_buffer_blue = {
        let mut vertex_buffer_blue = DtnVertexBuffer::new();
        vertex_buffer_blue.data = quad_far;
        graph.add_node(vertex_buffer_blue)
    };
    let quad_index_count = quad_indices.len() as u32;
    let index_buffer_blue = {
        let mut index_buffer_blue = DtnIndexBuffer::new();
        index_buffer_blue.data = quad_indices;
        graph.add_node(index_buffer_blue)
    };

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
        let mut pass_2 = DtnRenderPass::new();
        pass_2.label = Some("Far blue quad".into());
        pass_2.pipeline.connect(pipeline_blue);
        pass_2.render_size.connect(render_size);
        pass_2.set_depth_stencil_attachment(depth_stencil_attachment_2);
        pass_2.add_color_attachment("color", color_attachment_2);
        pass_2.add_vertex_buffer(vertex_buffer_blue);
        pass_2.set_index_buffer(index_buffer_blue);
        pass_2
            .vertex_end
            .connect(graph.add_node(DtnConstant::new(UintValue(quad_index_count))));
        graph.add_node(pass_2)
    };

    graph.set_output(pass_2.output_pin_named("color")?);
    Ok(Ir::from_graph(graph))
}
