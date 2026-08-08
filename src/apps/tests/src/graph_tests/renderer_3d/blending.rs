use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::DtnInitialColorAttachment;
use compiler::ir::*;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

/// Tests rendering with alpha transparency by drawing a semi-transparent magenta
/// triangle over an opaque cyan triangle (pipeline `ALPHA_BLENDING`).
pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    #[rustfmt::skip]
    let vertices = vec![
        // Background triangle (Cyan, opaque)
        -0.5f32,  0.5,   0.0, 1.0, 1.0, 1.0,
        -0.5,    -0.5,   0.0, 1.0, 1.0, 1.0,
         0.5,    -0.5,   0.0, 1.0, 1.0, 1.0,
        // Foreground triangle (Magenta, 50% alpha) overlapping
        -0.3,  0.7,   1.0, 0.0, 1.0, 0.5,
        -0.3, -0.3,   1.0, 0.0, 1.0, 0.5,
         0.7, -0.3,   1.0, 0.0, 1.0, 0.5,
    ];

    let indices = vec![0, 1, 2, 3, 4, 5];

    let vertex_buffer_layout = graph.add_node(DtnVertexBufferLayout::new(
        6 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 8,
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
        r#"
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
        "#,
        ShaderStage::Vertex,
    ));

    let fragment = graph.add_node(DtnShaderModule::wgsl(
        r#"
@fragment
fn main(@location(0) color: vec4f) -> @location(0) vec4f {
    return color;
}
        "#,
        ShaderStage::Fragment,
    ));

    let pipeline = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba8Unorm,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        }];
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        pipeline.add_vertex_buffer_layout(vertex_buffer_layout);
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
