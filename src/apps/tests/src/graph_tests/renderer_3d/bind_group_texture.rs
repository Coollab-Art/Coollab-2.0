use crate::Result;
use crate::graph_tests::horizontal_pattern;
use compiler::data_graph::*;
use compiler::gpu_helpers::{BindGroupLayouts, DtnInitialColorAttachment};
use compiler::ir::*;
use compiler::pin::*;
use compiler::reflect_bind_group_layouts;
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

/// Tests sampling an image texture in a shader via an `DtnBindGroup`, with the
/// bind-group layout reflected from the shaders rather than hand-written.
pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let vertices = vec![
        -0.5f32, -0.5, 0.0, 1.0, // bottom left (pos, uv)
        0.5, -0.5, 1.0, 1.0, // bottom right
        -0.5, 0.5, 0.0, 0.0, // top left
        0.5, 0.5, 1.0, 0.0, // top right
    ];
    let indices = vec![0, 1, 2, 2, 1, 3];

    let vertex_buffer_layout = graph.add_node(DtnVertexBufferLayout::new(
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
        let mut vertex_buffer = DtnVertexBuffer::new();
        vertex_buffer.data = vertices;
        graph.add_node(vertex_buffer)
    };
    let index_count = indices.len() as u32;
    let index_buffer = {
        let mut index_buffer = DtnIndexBuffer::new();
        index_buffer.data = indices;
        graph.add_node(index_buffer)
    };

    // Image loading
    let image = {
        let mut load = DtnLoadImage::new();
        load.path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(horizontal_pattern()))));
        graph.add_node(load)
    };

    // Sampler: textured geometry can minify, so it wants the mip chain.
    let sampler = {
        let mut sampler = DtnSampler::new();
        let linear = graph.add_node(DtnConstant::new(SamplerFilter::Linear));
        sampler.magnification.connect(linear);
        sampler.minification.connect(linear);
        sampler
            .mipmap_mode
            .connect(graph.add_node(DtnConstant::new(MipmapMode::Linear)));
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

    let vertex_shader = graph.add_node(DtnShaderModule::wgsl(VERTEX_WGSL, ShaderStage::Vertex));
    let fragment_shader =
        graph.add_node(DtnShaderModule::wgsl(FRAGMENT_WGSL, ShaderStage::Fragment));

    let pipeline = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        pipeline.vertex_shader.connect(vertex_shader);
        pipeline.fragment_shader.connect(fragment_shader);
        layouts.connect_to_pipeline(&mut pipeline);
        pipeline.add_vertex_buffer_layout(vertex_buffer_layout);
        graph.add_node(pipeline)
    };

    let render_size = graph.add_node(DtnRenderSize);

    let color_attachment = {
        let mut color_attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        color_attachment.size.connect(render_size);
        color_attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(color_attachment)
    };

    let render_pass = {
        let mut render_pass = DtnRenderPass::new();
        render_pass.add_bind_group(bind_group);
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(render_size);
        render_pass.add_color_attachment("color", color_attachment);
        render_pass.add_vertex_buffer(vertex_buffer);
        render_pass.set_index_buffer(index_buffer);
        render_pass
            .vertex_end
            .connect(graph.add_node(DtnConstant::new(UintValue(index_count))));
        graph.add_node(render_pass)
    };

    graph.set_output(render_pass.output_pin_named("color")?);

    Ok(Box::new(graph))
}
