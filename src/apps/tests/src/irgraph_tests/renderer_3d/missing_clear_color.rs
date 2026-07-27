use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::UintValue;

/// Tests rendering a basic 2D triangle without plugging a clear color into the
/// `IrnColorAttachment`. The image is uninitialized and uses `LoadOp::Load`,
/// which may zero-initialize or be undefined, but it must not panic. (This is the
/// one renderer_3d test that deliberately does NOT use `initial_color_attachment`,
/// since that helper always clears.)
pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::new();

    let vertices = vec![
        0.0f32, 0.5, // top
        -0.5, -0.5, // bottom left
        0.5, -0.5, // bottom right
    ];

    let v_buffer_layout = graph.add_node(IrnVertexBufferLayout::new(
        2 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 0,
            shader_location: 0,
        }],
    ));
    let vertex_count = vertices.len() as u32 / 2; // 2 floats per vertex (X, Y)
    let v_buffer = graph.add_node(IrnVertexBuffer::new(vertices));

    let vertex = graph.add_node(IrnShaderModule::wgsl(
        r#"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
};

@vertex
fn main(
    @location(0) position: vec2f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position, 0.0, 1.0);
    return out;
}
        "#,
        ShaderStage::Vertex,
    ));
    let fragment = graph.add_node(IrnShaderModule::wgsl(
        r#"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0, 1.0, 0.0, 1.0);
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

    let init_color = {
        let mut init_color = IrnUninitializedImage::new(wgpu::TextureFormat::Rgba8Unorm);
        init_color.input_pins.size.connect(render_size);
        graph.add_node(init_color)
    };

    // DELIBERATELY no clear color -> the attachment loads the uninitialized image.
    let color_attachment = {
        let mut color_attachment = IrnColorAttachment::new();
        color_attachment.input_pins.image.connect(init_color);
        graph.add_node(color_attachment)
    };

    let render_pass = {
        let mut render_pass = IrnRenderPass::new();
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(render_size);
        render_pass.add_color_attachment("color", color_attachment);
        render_pass.add_vertex_buffer(v_buffer);
        render_pass
            .vertex_end
            .connect(graph.add_node(IrnConstant::new(UintValue(vertex_count))));
        graph.add_node(render_pass)
    };

    graph.set_output(render_pass.output_pin_named("color")?);

    Ok(Ir::from_node(graph))
}
