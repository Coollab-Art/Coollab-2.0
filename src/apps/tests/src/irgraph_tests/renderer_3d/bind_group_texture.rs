use crate::Result;
use crate::irgraph_tests::horizontal_pattern;
use compiler_backend::ir::*;
use compiler_frontend::initial_color_attachment;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

/// Tests sampling an image texture in a shader via an `IrnBindGroup`.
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
            .connect(graph.add_node(IrnConstant::new(PathValue::new(horizontal_pattern()))));
        graph.add_node(load)
    };

    // Sampler: textured geometry can minify, so it wants the mip chain.
    let sampler = graph.add_node(IrnConstant::new(
        runtime::operations::prelude::TextureSampling::Trilinear,
    ));

    // Bind group setup
    let layout = graph.add_node(IrnBindGroupLayout {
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

    let bind_group = {
        let mut bind_group = IrnBindGroup::new();
        bind_group.label = Some("Texture Bind Group".into());
        bind_group.layout.connect(layout.output_pin());
        bind_group.add_entry("t_diffuse", image);
        bind_group.add_entry("s_diffuse", sampler);
        graph.add_node(bind_group)
    };

    let vertex_shader_module = graph.add_node(IrnShaderModule::wgsl(
        r#"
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
        "#,
        ShaderStage::Vertex,
    ));

    let fragment_shader_module = graph.add_node(IrnShaderModule::wgsl(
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

    let pipeline = {
        let mut pipeline = IrnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        pipeline.add_bind_group_layout(0, layout.output_pin());
        pipeline.vertex_shader.connect(vertex_shader_module);
        pipeline.fragment_shader.connect(fragment_shader_module);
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
        render_pass.set_index_buffer(index_buffer);
        render_pass
            .vertex_end
            .connect(graph.add_node(IrnConstant::new(UintValue(index_count))));
        graph.add_node(render_pass)
    };

    graph.set_output(render_pass.output_pin_named("color")?);

    Ok(Ir::from_node(graph))
}
