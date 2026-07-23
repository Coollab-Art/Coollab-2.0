use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::{
    prelude::{DtyUint, DtyVertexBuffer, DtyVertexBufferLayout, ShaderStage},
    wgpu,
};
use values::prelude::*;

/// Tests instanced rendering by drawing the same 2D triangle 3 times with different offsets per instance.
pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::default();

    let vertices = vec![
        0.0f32, 0.2, 0.0, // top
        -0.2, -0.2, 0.0, // bottom left
        0.2, -0.2, 0.0, // bottom right
    ];

    let instances = vec![
        -0.5f32, 0.0, 0.0, // instance 0: left
        0.0, 0.0, 0.0, // instance 1: center
        0.5, 0.0, 0.0, // instance 2: right
    ];

    let layout_pos = graph.add_node(IrnVertexBufferLayout::new(
        3 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }],
    ));
    let buf_pos = graph.add_node(IrnVertexBuffer::new(vertices));

    let layout_inst = graph.add_node(IrnVertexBufferLayout::new(
        3 * 4,
        wgpu::VertexStepMode::Instance,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 1,
        }],
    ));
    let buf_inst = graph.add_node(IrnVertexBuffer::new(instances));

    let vertex = graph.add_node(IrnShaderModule::wgsl(
        r#"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
};

@vertex
fn main(
    @location(0) position: vec3f,
    @location(1) offset: vec3f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position + offset, 1.0);
    return out;
}
        "#,
        ShaderStage::Vertex,
    ));
    let fragment = graph.add_node(IrnShaderModule::wgsl(
        r#"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0, 0.0, 1.0, 1.0);
}
        "#,
        ShaderStage::Fragment,
    ));

    let mut pipeline =
        IrnRenderPipeline::new(vec![wgpu::TextureFormat::Rgba8Unorm.into()], None, vec![]);
    pipeline.vertex_shader.connect(vertex);
    pipeline.fragment_shader.connect(fragment);

    let mut vbl_pin_0 = InputPin::<DtyVertexBufferLayout>::new("Layout 0");
    vbl_pin_0.connect(layout_pos);
    pipeline.vertex_buffer_layouts.push(vbl_pin_0);

    let mut vbl_pin_1 = InputPin::<DtyVertexBufferLayout>::new("Layout 1");
    vbl_pin_1.connect(layout_inst);
    pipeline.vertex_buffer_layouts.push(vbl_pin_1);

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

    let mut render_pass = IrnRenderPass::new(None, vec![], 3);
    render_pass.pipeline.connect(pipeline_node);
    render_pass.render_size.connect(render_size);

    let mut ca_pin = InputPin::new("Color Attachment 0");
    ca_pin.connect(color_attachment_node);
    render_pass.color_attachments.push(ca_pin);

    let mut vb_pin_0 = InputPin::<DtyVertexBuffer>::new("Vertex Buffer 0");
    vb_pin_0.connect(buf_pos);
    render_pass.vertex_buffers.push(vb_pin_0);

    let mut vb_pin_1 = InputPin::<DtyVertexBuffer>::new("Vertex Buffer 1");
    vb_pin_1.connect(buf_inst);
    render_pass.vertex_buffers.push(vb_pin_1);

    let instance_end_node = graph.add_node(IrnConstant::new(UintValue(3)));
    let mut instance_end_pin = InputPin::<DtyUint>::new("instance_end");
    instance_end_pin.connect(instance_end_node);
    render_pass.instance_end = Some(instance_end_pin);

    let output = graph.add_node(render_pass);
    graph.set_output(output);

    Ok(Ir::from_node(graph))
}
