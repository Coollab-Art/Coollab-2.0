use crate::gpu::bind_group_layout::*;
use crate::prelude::*;

pub fn make_fullscreen_pipeline(
    ctx: &WgpuContext,
    texture_format: &wgpu::TextureFormat,
    desc: &FullscreenPipelineDesc,
) -> wgpu::RenderPipeline {
    let frag_shader = ctx
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: desc.fragment_source.clone(),
        });

    // TODO the ver_shader should be static since it's the same for all FullscreenPipelines
    let vert_shader = ctx
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(
                // TODO use include_bytes instead of coding the shader here
                r#"
struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2f,
};

@vertex
fn vs_main(
    @builtin(vertex_index) in_vertex_index: u32,
) -> VertexOutput {
    // We use a trick explained here https://stackoverflow.com/a/59739538
    // to draw fullscreen with a single triangle.
    // This is supposed to be more efficient than two triangles

    var out: VertexOutput;
    const positions = array<vec2f, 3>(vec2f(-1., -1.), vec2f(3., -1.), vec2f(-1., 3.));
    let position = positions[in_vertex_index];
    out.clip_position = vec4<f32>(position, 0.0, 1.0);
    out.uv = 0.5 * position + vec2f(0.5);
    return out;
}
            "#,
            )),
        });

    let bind_group_layouts = desc
        .bind_group_layouts
        .iter()
        .map(|desc| make_bind_group_layout(ctx, &desc))
        .collect::<Vec<wgpu::BindGroupLayout>>();

    let bind_group_layouts_refs = bind_group_layouts
        .iter()
        .collect::<Vec<&wgpu::BindGroupLayout>>();

    let pipeline_layout = ctx
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &bind_group_layouts_refs,
            push_constant_ranges: &[],
        });

    let pipeline = ctx
        .device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, // TODO add Label param, and reuse it as the frag and vert label (with suffix)
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &vert_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &frag_shader,
                entry_point: desc.entry_point,
                targets: &[Some((*texture_format).into())],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

    pipeline
}
