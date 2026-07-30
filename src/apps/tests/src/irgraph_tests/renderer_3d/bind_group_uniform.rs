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
        0.0f32, 0.5, // top
        -0.5, -0.5, // bottom left
        0.5, -0.5, // bottom right
    ];

    let vertex_buffer_layout = graph.add_node(IrnVertexBufferLayout::new(
        2 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 0,
            shader_location: 0,
        }],
    ));
    let vertex_count = vertices.len() as u32 / 2; // 2 floats per vertex (X, Y)
    let vertex_buffer = {
        let mut vertex_buffer = IrnVertexBuffer::new();
        vertex_buffer.data = vertices;
        graph.add_node(vertex_buffer)
    };

    // Uniform buffer setup
    let ubo_layout = UboLayoutDesc {
        size: 16, // vec4f is 16 bytes
        fields: vec![UboFieldDesc {
            name: "u_color".into(),
            offset: 0,
            data_type: DataType::Vec4,
        }],
    };
    let color_val = graph.add_node(IrnConstant::new(Vec4Value([1.0, 0.0, 1.0, 1.0].into())));
    let uniform_buffer = {
        let mut uniform_buffer = IrnUniformBuffer::new(ubo_layout);
        uniform_buffer.label = Some("Color UBO".into());
        uniform_buffer
            .input_pin("u_color")
            .unwrap()
            .connect(color_val)
            .unwrap();
        graph.add_node(uniform_buffer)
    };

    // Bind group setup
    let layout = graph.add_node(IrnBindGroupLayout {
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

    let bind_group = {
        let mut bind_group = IrnBindGroup::new();
        bind_group.label = Some("UBO Bind Group".into());
        bind_group.layout.connect(layout.output_pin());
        bind_group.add_entry("u_color_block", uniform_buffer);
        graph.add_node(bind_group)
    };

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

    let pipeline = {
        let mut pipeline = IrnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        pipeline.add_bind_group_layout(0, layout.output_pin());
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        pipeline.add_vertex_buffer_layout(vertex_buffer_layout);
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
        render_pass.add_bind_group(0, bind_group.output_pin());
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(render_size);
        render_pass.add_color_attachment("color", color_attachment);
        render_pass.add_vertex_buffer(vertex_buffer);
        render_pass
            .vertex_end
            .connect(graph.add_node(IrnConstant::new(UintValue(vertex_count))));
        graph.add_node(render_pass)
    };

    graph.set_output(render_pass.output_pin_named("color")?);

    Ok(Ir::from_node(graph))
}
