use crate::Result;
use crate::irgraph_tests::horizontal_pattern;
use compiler_backend::ir::*;
use compiler_frontend::{BindGroupLayouts, initial_color_attachment, reflect_bind_group_layouts};
use runtime::operations::{
    prelude::{MipmapMode, SamplerFilter, ShaderStage},
    wgpu,
};
use values::prelude::*;

const VERTEX_WGSL: &str = r#"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
};
@vertex
fn main(
    @location(0) position: vec2f,
    @location(1) uv: vec2f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position, 0.0, 1.0);
    out.uv = uv;
    return out;
}
"#;

const FRAGMENT_WGSL: &str = r#"
@group(0) @binding(0) var t_diffuse: texture_2d<f32>;
@group(0) @binding(1) var s_diffuse: sampler;

@fragment
fn main(@location(0) uv: vec2f) -> @location(0) vec4f {
    return textureSample(t_diffuse, s_diffuse, uv);
}
"#;

/// Tests sampling an image texture in a shader via an `IrnBindGroup`, with the
/// bind-group layout reflected from the shaders rather than hand-written.
pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::new();

    let vertices = vec![
        -0.5f32, -0.5, 0.0, 1.0, // bottom left (pos, uv)
        0.5, -0.5, 1.0, 1.0, // bottom right
        -0.5, 0.5, 0.0, 0.0, // top left
        0.5, 0.5, 1.0, 0.0, // top right
    ];
    let indices = vec![0, 1, 2, 2, 1, 3];

    let vertex_buffer_layout = graph.add_node(IrnVertexBufferLayout::new(
        4 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 8,
                shader_location: 1,
            },
        ],
    ));
    let vertex_buffer = {
        let mut vertex_buffer = IrnVertexBuffer::new();
        vertex_buffer.data = vertices;
        graph.add_node(vertex_buffer)
    };
    let index_count = indices.len() as u32;
    let index_buffer = {
        let mut index_buffer = IrnIndexBuffer::new();
        index_buffer.data = indices;
        graph.add_node(index_buffer)
    };

    // Image loading
    let image = {
        let mut load = IrnLoadImage::new();
        load.input_pins
            .path
            .connect(graph.add_node_constant(PathValue::new(horizontal_pattern())));
        graph.add_node(load)
    };

    // Sampler: textured geometry can minify, so it wants the mip chain.
    let sampler = {
        let mut sampler = IrnSampler::new();
        let linear = graph.add_node_constant(SamplerFilter::Linear);
        sampler.input_pins.magnification.connect(linear);
        sampler.input_pins.minification.connect(linear);
        sampler
            .input_pins
            .mipmap_mode
            .connect(graph.add_node_constant(MipmapMode::Linear));
        graph.add_node(sampler)
    };

    let vertex_module = naga::front::wgsl::parse_str(VERTEX_WGSL).unwrap();
    let fragment_module = naga::front::wgsl::parse_str(FRAGMENT_WGSL).unwrap();

    let mut layouts = BindGroupLayouts::add_to_graph(
        &mut graph,
        reflect_bind_group_layouts(&[
            (&vertex_module, wgpu::ShaderStages::VERTEX),
            (&fragment_module, wgpu::ShaderStages::FRAGMENT),
        ])?,
        "Texture",
    );
    let bind_group = layouts.build_bind_group(
        &mut graph,
        0,
        Some("Texture Bind Group".into()),
        vec![
            ("t_diffuse".to_owned(), image.into_output_pin()),
            ("s_diffuse".to_owned(), sampler.into_output_pin()),
        ],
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
        render_pass.set_index_buffer(index_buffer);
        render_pass
            .vertex_end
            .connect(graph.add_node_constant(UintValue(index_count)));
        graph.add_node(render_pass)
    };

    graph.set_output(render_pass.output_pin_named("color")?);

    Ok(Ir::from_node(graph))
}
