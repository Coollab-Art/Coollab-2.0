use crate::gpu::bind_group_layout::*;
use crate::prelude::*;

/// Compile a shader module from its source, capturing wgpu's async validation
/// errors (see `27-Wgpu Error Handling.md`). Used by `OpShaderModule`.
pub fn make_shader_module(
    ctx: &WgpuContext,
    source: wgpu::ShaderSource,
) -> Result<wgpu::ShaderModule> {
    let error_scope = ctx.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = ctx
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source,
        });
    if let Some(error) = pollster::block_on(error_scope.pop()) {
        return Err(format!("GPU failed to compile shader: {error}").into());
    }
    Ok(module)
}

/// Build the bind-group layouts a pipeline binds against, derived from the
/// descriptors. Used by `OpRenderPipeline`; the layouts are then reused by
/// `OpRenderPass` to create its bind groups (one source of truth, no drift).
pub fn make_bind_group_layouts(
    ctx: &WgpuContext,
    bind_group_layouts_desc: &[BindGroupLayoutDesc],
) -> Result<Vec<wgpu::BindGroupLayout>> {
    let bind_group_count = bind_group_layouts_desc.len() as u32;
    let max_bind_groups = ctx.device.limits().max_bind_groups;
    if bind_group_count > max_bind_groups {
        return Err(format!(
            "Shader requires {bind_group_count} bind groups but the GPU only supports {max_bind_groups}. This shader has too many textures/uniforms for your hardware."
        ).into());
    }
    Ok(bind_group_layouts_desc
        .iter()
        .map(|desc| make_bind_group_layout(ctx, desc))
        .collect())
}

/// Link a render pipeline from already-compiled shader modules, the
/// already-built bind-group layouts, and the target format. Captures wgpu's
/// async validation errors (see `27-Wgpu Error Handling.md`). Used by
/// `OpRenderPipeline`.
pub fn link_render_pipeline(
    ctx: &WgpuContext,
    texture_format: &wgpu::TextureFormat,
    depth_format: Option<wgpu::TextureFormat>,
    vertex: &CompiledShader,
    fragment: &CompiledShader,
    bind_group_layouts: &[wgpu::BindGroupLayout],
    vertex_buffer_layouts: &[wgpu::VertexBufferLayout],
) -> Result<wgpu::RenderPipeline> {
    let error_scope = ctx.device.push_error_scope(wgpu::ErrorFilter::Validation);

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
                module: &vertex.module,
                entry_point: Some(&vertex.entry_point),
                buffers: vertex_buffer_layouts,
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &fragment.module,
                entry_point: Some(&fragment.entry_point),
                targets: &[Some((*texture_format).into())],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: depth_format.map(|format| wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

    if let Some(error) = pollster::block_on(error_scope.pop()) {
        return Err(format!("GPU failed to link render pipeline: {error}").into());
    }

    Ok(pipeline)
}
