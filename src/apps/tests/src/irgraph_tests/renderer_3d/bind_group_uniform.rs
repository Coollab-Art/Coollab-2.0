use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::initial_color_attachment;
use runtime::operations::prelude::DataType;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

/// Tests passing data from the CPU to the GPU via an `IrnUniformBuffer` + `IrnBindGroup`.
pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::new();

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
    let color_val_node = graph.add_node(IrnConstant::new(Vec4Value([1.0, 0.0, 1.0, 1.0].into())));
    ubo.input_pin("u_color")
        .unwrap()
        .connect(color_val_node)
        .unwrap();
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
    pipeline.add_vertex_buffer_layout(v_buffer_layout);
    let pipeline_node = graph.add_node(pipeline);

    let render_size = graph.add_node(IrnRenderSize);

    let color_attachment_node = initial_color_attachment(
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

    let mut render_pass = IrnRenderPass::new(None, vec![(0, bind_group.output_pin())], 3);
    render_pass.pipeline.connect(pipeline_node);
    render_pass.render_size.connect(render_size);
    render_pass.add_color_attachment("color", color_attachment_node);
    render_pass.add_vertex_buffer(v_buffer);

    let output = graph.add_node(render_pass).output_pin_named("color")?;
    graph.set_output(output);

    Ok(Ir::from_node(graph))
}
