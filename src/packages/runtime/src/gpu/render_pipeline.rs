use crate::gpu::bind_group_layout::*;
use crate::prelude::*;

pub fn make_render_pipeline(
    ctx: &WgpuContext,
    texture_format: &wgpu::TextureFormat,
    desc: &RenderPipelineDesc,
    bind_group_layouts_desc: &[BindGroupLayoutDesc],
) -> Result<(wgpu::RenderPipeline, Vec<wgpu::BindGroupLayout>)> {
    let bind_group_count = bind_group_layouts_desc.len() as u32;
    let max_bind_groups = ctx.device.limits().max_bind_groups;
    if bind_group_count > max_bind_groups {
        return Err(format!(
            "Shader requires {bind_group_count} bind groups but the GPU only supports {max_bind_groups}. This shader has too many textures/uniforms for your hardware."
        ).into());
    }

    // Capture GPU validation errors (e.g. NVIDIA NVVM compilation failures)
    // that wgpu reports asynchronously instead of returning as Result.
    // Without this, the default uncaptured error handler would panic.
    // See `27-Wgpu Error Handling.md`
    let error_scope = ctx.device.push_error_scope(wgpu::ErrorFilter::Validation);

    let frag_shader = ctx
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: desc.fragment_source.clone(),
        });

    let vert_shader = ctx
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: desc.vertex_source.clone(),
        });

    let bind_group_layouts = bind_group_layouts_desc
        .iter()
        .map(|desc| make_bind_group_layout(ctx, desc))
        .collect::<Vec<wgpu::BindGroupLayout>>();

    let bind_group_layouts_refs = bind_group_layouts
        .iter()
        .map(Some)
        .collect::<Vec<Option<&wgpu::BindGroupLayout>>>();

    let pipeline_layout = ctx
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &bind_group_layouts_refs,
            immediate_size: 0,
        });

    let pipeline = ctx
        .device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, // TODO(GPU) add Label param, and reuse it as the frag and vert label (with suffix)
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &vert_shader,
                entry_point: desc.vertex_entry_point,
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &frag_shader,
                entry_point: desc.fragment_entry_point,
                targets: &[Some((*texture_format).into())],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

    if let Some(error) = pollster::block_on(error_scope.pop()) {
        return Err(format!("GPU failed to compile shader: {error}").into());
    }

    Ok((pipeline, bind_group_layouts))
}
