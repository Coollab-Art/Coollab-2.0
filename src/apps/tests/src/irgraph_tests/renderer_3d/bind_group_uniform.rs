use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::prelude::DataType;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

/// Tests passing data from the CPU to the GPU using an `IrnUniformBuffer` and an `IrnBindGroup`.
pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::default();

    let vertices = vec![
        0.0f32, 0.5, 0.0, // top
        -0.5, -0.5, 0.0, // bottom left
        0.5, -0.5, 0.0, // bottom right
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

    // Uniform buffer setup
    let ubo_layout = UboLayoutDesc {
        size: 16, // vec4f is 16 bytes
        fields: vec![UboFieldDesc {
            name: "u_color".into(),
            offset: 0,
            data_type: DataType::Vec4,
        }],
    };
    let mut ubo = IrnUniformBuffer::new(Some("Color UBO".into()), ubo_layout);
    let color_val = IrnConstant::new(Vec4Value([1.0, 0.0, 1.0, 1.0].into()));
    let color_val_node = graph.add_node(color_val);
    ubo.input_pin("u_color").unwrap().connect(color_val_node).unwrap();
    let ubo_node = graph.add_node(ubo);

    // Bind group setup
    let layout_node = graph.add_node(IrnBindGroupLayout {
        label: Some("UBO Bind Group Layout".into()),
        layout: BindGroupLayout {
            entries: vec![BindGroupLayoutEntry {
                name: "u_color_block".into(),
                entry: wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            }],
        },
    });

    let bind_group = graph.add_node(IrnBindGroup::new(
        Some("UBO Bind Group".into()),
        layout_node.output_pin(),
        vec![InputPin::new_connected("u_color_block", ubo_node)],
    ));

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
struct ColorBlock {
    u_color: vec4f,
}
@group(0) @binding(0) var<uniform> u_color_block: ColorBlock;

@fragment
fn main() -> @location(0) vec4f {
    return u_color_block.u_color;
}
        "#,
        ShaderStage::Fragment,
    ));

    let mut pipeline = IrnRenderPipeline::new(
        vec![wgpu::TextureFormat::Rgba8Unorm.into()],
        None,
        vec![Some(layout_node.output_pin())],
    );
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

    let mut render_pass = IrnRenderPass::new(None, vec![(0, bind_group.output_pin())], 3);
    render_pass.pipeline.connect(pipeline_node);
    render_pass.render_size.connect(render_size);

    let mut ca_pin = InputPin::new("Color Attachment 0");
    ca_pin.connect(color_attachment_node);
    render_pass.color_attachments.push(ca_pin);

    let mut vb_pin = InputPin::new("Vertex Buffer 0");
    vb_pin.connect(v_buffer);
    render_pass.vertex_buffers.push(vb_pin);

    let output = graph.add_node(render_pass);
    graph.set_output(output);

    Ok(Ir::from_node(graph))
}
