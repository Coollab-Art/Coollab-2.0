use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::initial_color_attachment;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

/// Tests rendering a basic 2D quad using a vertex buffer and an index buffer.
pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::new();

    let vertices = vec![
        -0.5f32, 0.5, 0.0, // top left
        0.5, 0.5, 0.0, // top right
        -0.5, -0.5, 0.0, // bottom left
        0.5, -0.5, 0.0, // bottom right
    ];

    let indices = vec![
        0, 2, 1, // first triangle
        1, 2, 3, // second triangle
    ];

    let v_buffer_layout = graph.add_node(IrnVertexBufferLayout::new(
        3 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }],
    ));
    let v_buffer = graph.add_node(IrnVertexBuffer::new(vertices));
    let index_count = indices.len() as u32;
    let i_buffer = graph.add_node(IrnIndexBuffer::new(indices));

    let vertex = graph.add_node(IrnShaderModule::wgsl(
        r#"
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
        "#,
        ShaderStage::Vertex,
    ));
    let fragment = graph.add_node(IrnShaderModule::wgsl(
        r#"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(0.0, 1.0, 1.0, 1.0);
}
        "#,
        ShaderStage::Fragment,
    ));

    let pipeline = {
        let mut pipeline = IrnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        pipeline.add_vertex_buffer_layout(v_buffer_layout);
        graph.add_node(pipeline)
    };

    let render_size = graph.add_node(IrnRenderSize);

    let color_attachment = initial_color_attachment(
        &mut graph,
        render_size,
        wgpu::TextureFormat::Rgba8Unorm,
        ColorValue {
            r: 0.1,
            g: 0.1,
            b: 0.1,
            a: 1.0,
        },
    );

    let render_pass = {
        let mut render_pass = IrnRenderPass::new();
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(render_size);
        render_pass.add_color_attachment("color", color_attachment);
        render_pass.add_vertex_buffer(v_buffer);
        render_pass.set_index_buffer(i_buffer);
        render_pass
            .vertex_end
            .connect(graph.add_node(IrnConstant::new(UintValue(index_count))));
        graph.add_node(render_pass)
    };

    graph.set_output(render_pass.output_pin_named("color")?);

    Ok(Ir::from_node(graph))
}
