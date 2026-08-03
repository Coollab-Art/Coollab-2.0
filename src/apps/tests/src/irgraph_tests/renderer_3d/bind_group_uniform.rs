use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::{
    BindGroupLayouts, initial_color_attachment, reflect_bind_group_layouts, reflect_ubo_layout,
};
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

const VERTEX_WGSL: &str = r#"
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
"#;

const FRAGMENT_WGSL: &str = r#"
struct ColorBlock {
    u_color: vec4f,
}
@group(0) @binding(0) var<uniform> u_color_block: ColorBlock;

@fragment
fn main() -> @location(0) vec4f {
    return u_color_block.u_color;
}
"#;

/// Tests passing data from the CPU to the GPU via an `IrnUniformBuffer` + `IrnBindGroup`,
/// with the UBO and bind-group layouts reflected from the shaders rather than hand-written.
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

    let vertex_module = naga::front::wgsl::parse_str(VERTEX_WGSL).unwrap();
    let fragment_module = naga::front::wgsl::parse_str(FRAGMENT_WGSL).unwrap();

    // Uniform buffer, its field layout reflected from the shader's `ColorBlock` block.
    let color_val = graph.add_node_constant(Vec4Value([1.0, 0.0, 1.0, 1.0].into()));
    let uniform_buffer = {
        let mut uniform_buffer =
            IrnUniformBuffer::new(reflect_ubo_layout(&fragment_module, "ColorBlock")?);
        uniform_buffer.label = Some("Color UBO".into());
        uniform_buffer
            .input_pin("u_color")
            .unwrap()
            .connect(color_val)
            .unwrap();
        graph.add_node(uniform_buffer)
    };

    let mut layouts = BindGroupLayouts::add_to_graph(
        &mut graph,
        reflect_bind_group_layouts(&[
            (&vertex_module, wgpu::ShaderStages::VERTEX),
            (&fragment_module, wgpu::ShaderStages::FRAGMENT),
        ])?,
        "UBO",
    );
    let bind_group = layouts.build_bind_group(
        &mut graph,
        0,
        Some("UBO Bind Group".into()),
        vec![("u_color_block".to_owned(), uniform_buffer.into_output_pin())],
    )?;
    layouts.verify_all_bind_groups_created()?;

    let vertex_shader = graph.add_node(IrnShaderModule::wgsl(VERTEX_WGSL, ShaderStage::Vertex));
    let fragment_shader =
        graph.add_node(IrnShaderModule::wgsl(FRAGMENT_WGSL, ShaderStage::Fragment));

    let pipeline = {
        let mut pipeline = IrnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        pipeline.vertex_shader.connect(vertex_shader);
        pipeline.fragment_shader.connect(fragment_shader);
        layouts.connect_to_pipeline(&mut pipeline);
        pipeline.add_vertex_buffer_layout(vertex_buffer_layout);
        graph.add_node(pipeline)
    };

    let render_size = graph.add_node(IrnRenderSize);

    let color_attachment = initial_color_attachment(
        &mut graph,
        render_size,
        wgpu::TextureFormat::Rgba8Unorm,
        ColorValue::new(0.1, 0.1, 0.1, 1.0),
    );

    let render_pass = {
        let mut render_pass = IrnRenderPass::new();
        render_pass.add_bind_group(0, bind_group);
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(render_size);
        render_pass.add_color_attachment("color", color_attachment);
        render_pass.add_vertex_buffer(vertex_buffer);
        render_pass
            .vertex_end
            .connect(graph.add_node_constant(UintValue(vertex_count)));
        graph.add_node(render_pass)
    };

    graph.set_output(render_pass.output_pin_named("color")?);

    Ok(Ir::from_node(graph))
}
