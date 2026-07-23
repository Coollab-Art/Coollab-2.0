use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::{prelude::ShaderStage, wgpu};

/// Tests depth sorting using a Z-buffer. Draws a closer red triangle first, and a further blue triangle second.
pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::default();

    #[rustfmt::skip]
    let vertices = vec![
        // Triangle 1 (Cyan, closer Z=0.2, drawn first)
        -0.5f32,  0.5, 0.2,   0.0, 1.0, 1.0, 1.0,
        -0.5,    -0.5, 0.2,   0.0, 1.0, 1.0, 1.0,
         0.5,    -0.5, 0.2,   0.0, 1.0, 1.0, 1.0,
        // Triangle 2 (Magenta, further away Z=0.8, drawn second)
        // If depth sorting works, this should NOT draw over the cyan triangle.
        -0.3,  0.7, 0.8,   1.0, 0.0, 1.0, 1.0,
        -0.3, -0.3, 0.8,   1.0, 0.0, 1.0, 1.0,
         0.7, -0.3, 0.8,   1.0, 0.0, 1.0, 1.0,
    ];

    let indices = vec![0, 1, 2, 3, 4, 5];

    let v_buffer_layout = graph.add_node(IrnVertexBufferLayout::new(
        7 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 12,
                shader_location: 1,
            },
        ],
    ));
    let v_buffer = graph.add_node(IrnVertexBuffer::new(vertices));
    let i_buffer = graph.add_node(IrnIndexBuffer::new(indices));

    let vertex = graph.add_node(IrnShaderModule::wgsl(
        r#"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) color: vec4f,
};
@vertex
fn main(
    @location(0) position: vec3f,
    @location(1) color: vec4f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position, 1.0);
    out.color = color;
    return out;
}
        "#,
        ShaderStage::Vertex,
    ));

    let fragment = graph.add_node(IrnShaderModule::wgsl(
        r#"
@fragment
fn main(@location(0) color: vec4f) -> @location(0) vec4f {
    return color;
}
        "#,
        ShaderStage::Fragment,
    ));

    let mut pipeline = IrnRenderPipeline::new(
        vec![wgpu::TextureFormat::Rgba8Unorm.into()],
        Some(wgpu::TextureFormat::Depth32Float),
        vec![],
    );
    pipeline.vertex_shader.connect(vertex);
    pipeline.fragment_shader.connect(fragment);

    let mut vbl_pin = InputPin::new("Layout 0");
    vbl_pin.connect(v_buffer_layout);
    pipeline.vertex_buffer_layouts.push(vbl_pin);
    let pipeline_node = graph.add_node(pipeline);

    let render_size = graph.add_node(IrnRenderSize);

    // Depth attachment setup
    let mut uninit_depth = IrnUninitializedImage::new(wgpu::TextureFormat::Depth32Float);
    uninit_depth.input_pins.size.connect(render_size);
    let uninit_depth_node = graph.add_node(uninit_depth);

    let mut depth_attachment = IrnDepthStencilAttachment::default();
    depth_attachment.input_pins.image.connect(uninit_depth_node);
    let clear_depth = IrnConstant::new(values::prelude::FloatValue(1.0));
    let clear_depth_node = graph.add_node(clear_depth);
    let clear_depth_pin = depth_attachment
        .input_pins
        .clear_depth
        .insert(InputPin::new("clear_depth"));
    clear_depth_pin.connect(clear_depth_node);
    let depth_attachment_node = graph.add_node(depth_attachment);

    // Color attachment setup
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

    let mut render_pass = IrnRenderPass::new(None, vec![], 6);
    render_pass.pipeline.connect(pipeline_node);
    render_pass.render_size.connect(render_size);

    let depth_pin = render_pass
        .depth_stencil_attachment
        .insert(InputPin::new("depth_stencil_attachment"));
    depth_pin.connect(depth_attachment_node);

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
