use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::DtnInitialColorAttachment;
use compiler::ir::*;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

/// Tests rendering a 2D triangle from two separate vertex buffers (layout 0 for
/// position, layout 1 for color).
pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // Buffer 0: Positions
    let positions = vec![
        0.0f32, 0.5, // top
        -0.5, -0.5, // bottom left
        0.5, -0.5, // bottom right
    ];

    // Buffer 1: Colors
    let colors = vec![
        1.0f32, 1.0, 0.0, // yellow
        1.0, 0.0, 1.0, // magenta
        0.0, 1.0, 1.0, // cyan
    ];

    let position_vertex_buffer_layout = graph.add_node(DtnVertexBufferLayout::new(
        2 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 0,
            shader_location: 0,
        }],
    ));
    let vertex_count = positions.len() as u32 / 2; // 2 floats per vertex (X, Y)
    let position_vertex_buffer = {
        let mut vertex_buffer_pos = DtnVertexBuffer::new();
        vertex_buffer_pos.data = positions;
        graph.add_node(vertex_buffer_pos)
    };

    let color_vertex_buffer_layout = graph.add_node(DtnVertexBufferLayout::new(
        3 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 1,
        }],
    ));
    let color_vertex_buffer = {
        let mut vertex_buffer_col = DtnVertexBuffer::new();
        vertex_buffer_col.data = colors;
        graph.add_node(vertex_buffer_col)
    };

    let vertex = graph.add_node(DtnShaderModule::wgsl(
        r#"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) color: vec3f,
};

@vertex
fn main(
    @location(0) position: vec2f,
    @location(1) color: vec3f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position, 0.0, 1.0);
    out.color = color;
    return out;
}
        "#,
        ShaderStage::Vertex,
    ));
    let fragment = graph.add_node(DtnShaderModule::wgsl(
        r#"
@fragment
fn main(@location(0) color: vec3f) -> @location(0) vec4f {
    return vec4f(color, 1.0);
}
        "#,
        ShaderStage::Fragment,
    ));

    let pipeline = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        pipeline.add_vertex_buffer_layout(position_vertex_buffer_layout);
        pipeline.add_vertex_buffer_layout(color_vertex_buffer_layout);
        graph.add_node(pipeline)
    };

    let render_size = graph.add_node(DtnRenderSize);

    let color_attachment = {
        let mut color_attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        color_attachment.size.connect(render_size);
        color_attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(color_attachment)
    };

    let render_pass = {
        let mut render_pass = DtnRenderPass::new();
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(render_size);
        render_pass.add_color_attachment("color", color_attachment);
        render_pass.add_vertex_buffer(position_vertex_buffer);
        render_pass.add_vertex_buffer(color_vertex_buffer);
        render_pass
            .vertex_end
            .connect(graph.add_node(DtnConstant::new(UintValue(vertex_count))));
        graph.add_node(render_pass)
    };

    graph.set_output(render_pass.output_pin_named("color")?);

    Ok(Box::new(graph))
}
