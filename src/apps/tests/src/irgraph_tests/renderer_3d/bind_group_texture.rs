use crate::Result;
use crate::irgraph_tests::horizontal_pattern;
use compiler_backend::ir::*;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

/// Tests sampling an image texture in a shader using an `IrnBindGroup`.
pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::default();

    let vertices = vec![
        -0.5f32, -0.5, 0.0, 0.0, 1.0, // bottom left (pos, uv)
        0.5, -0.5, 0.0, 1.0, 1.0, // bottom right
        -0.5, 0.5, 0.0, 0.0, 0.0, // top left
        0.5, 0.5, 0.0, 1.0, 0.0, // top right
    ];
    let indices = vec![0, 1, 2, 2, 1, 3];

    let v_buffer_layout = graph.add_node(IrnVertexBufferLayout::new(
        5 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 12,
                shader_location: 1,
            },
        ],
    ));
    let v_buffer = graph.add_node(IrnVertexBuffer::new(vertices));
    let i_buffer = graph.add_node(IrnIndexBuffer::new(indices));

    // Image loading
    let mut load = IrnLoadImage::new(false);
    load.input_pins
        .path
        .connect(graph.add_node(IrnConstant::new(PathValue::new(horizontal_pattern()))));
    let image_node = graph.add_node(load);

    // Sampler
    let sampler = graph.add_node(IrnConstant::new(
        runtime::operations::prelude::InterpolationFilter::Linear,
    ));

    // Bind group setup
    let layout_node = graph.add_node(IrnBindGroupLayout {
        label: Some("Texture Bind Group Layout".into()),
        layout: BindGroupLayout {
            entries: vec![
                BindGroupLayoutEntry {
                    name: "t_diffuse".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                },
                BindGroupLayoutEntry {
                    name: "s_diffuse".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                },
            ],
        },
    });

    let bind_group = graph.add_node(IrnBindGroup::new(
        Some("Texture Bind Group".into()),
        layout_node.output_pin(),
        vec![
            InputPin::new_connected("t_diffuse", image_node),
            InputPin::new_connected("s_diffuse", sampler),
        ],
    ));

    let vertex = graph.add_node(IrnShaderModule::wgsl(
        r#"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
};
@vertex
fn main(
    @location(0) position: vec3f,
    @location(1) uv: vec2f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position, 1.0);
    out.uv = uv;
    return out;
}
        "#,
        ShaderStage::Vertex,
    ));

    let fragment = graph.add_node(IrnShaderModule::wgsl(
        r#"
@group(0) @binding(0) var t_diffuse: texture_2d<f32>;
@group(0) @binding(1) var s_diffuse: sampler;

@fragment
fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    return textureSample(t_diffuse, s_diffuse, uv);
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

    let mut render_pass = IrnRenderPass::new(None, vec![(0, bind_group.output_pin())], 6);
    render_pass.pipeline.connect(pipeline_node);
    render_pass.render_size.connect(render_size);
    render_pass.index_buffer.connect(i_buffer);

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
