use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::{prelude::ShaderStage, wgpu};

/// Tests rendering a basic 2D quad using a vertex buffer and an index buffer.
pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::default();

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

    let mut pipeline =
        IrnRenderPipeline::new(vec![wgpu::TextureFormat::Rgba8Unorm.into()], None, vec![]);
    pipeline.vertex_shader.connect(vertex);
    pipeline.fragment_shader.connect(fragment);

    let mut vbl_pin = InputPin::new("Layout 0");
    vbl_pin.connect(v_buffer_layout);
    pipeline.vertex_buffer_layouts.push(vbl_pin);
    let pipeline_node = graph.add_node(pipeline);

    let render_size = graph.add_node(IrnRenderSize);

    let mut init_color = IrnUninitializedImage::new(wgpu::TextureFormat::Rgba8Unorm);
    init_color.input_pins.size.connect(render_size);
    let init_color_node = graph.add_node(init_color);

    let mut color_attachment = IrnColorAttachment::default();
    color_attachment.input_pins.image.connect(init_color_node);
    let clear_color = IrnConstant::new(values::prelude::ColorValue {
        r: 0.1,
        g: 0.1,
        b: 0.1,
        a: 1.0,
    });
    let clear_color_node = graph.add_node(clear_color);
    let clear_color_pin = color_attachment
        .input_pins
        .clear_color
        .insert(InputPin::new("clear_color"));
    clear_color_pin.connect(clear_color_node);
    let color_attachment_node = graph.add_node(color_attachment);

    let mut render_pass = IrnRenderPass::new(None, vec![], 0); // index count isn't specified here
    render_pass.pipeline.connect(pipeline_node);
    render_pass.render_size.connect(render_size);

    let mut ca_pin = InputPin::new("Color Attachment 0");
    ca_pin.connect(color_attachment_node);
    render_pass.color_attachments.push(ca_pin);

    let mut vb_pin = InputPin::new("Vertex Buffer 0");
    vb_pin.connect(v_buffer);
    render_pass.vertex_buffers.push(vb_pin);

    render_pass.index_buffer.connect(i_buffer);

    let output = graph.add_node(render_pass);
    graph.set_output(output);

    Ok(Ir::from_node(graph))
}
