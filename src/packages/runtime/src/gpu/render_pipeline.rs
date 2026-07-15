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

/// Link a render pipeline from already-compiled shader modules, the
/// already-built bind-group layouts, and the target format. A `None` layout is
/// an empty `@group(N)` slot: it keeps the array index-aligned (slot N is
/// `@group(N)`, a wgpu requirement) without demanding a bind group be set at
/// draw. Captures wgpu's async validation errors (see `27-Wgpu Error
/// Handling.md`). Used by `OpRenderPipeline`. See
/// `121-Render Pass Bind Group Indices.md` for the `None`-hole model.
pub fn link_render_pipeline(
    ctx: &WgpuContext,
    color_targets: &[wgpu::ColorTargetState],
    depth_format: Option<wgpu::TextureFormat>,
    vertex: &CompiledShader,
    fragment: &CompiledShader,
    bind_group_layouts: &[Option<wgpu::BindGroupLayout>],
    vertex_buffer_layouts: &[wgpu::VertexBufferLayout],
) -> Result<wgpu::RenderPipeline> {
    let error_scope = ctx.device.push_error_scope(wgpu::ErrorFilter::Validation);

    let bind_group_layouts_refs = bind_group_layouts
        .iter()
        .map(|layout| layout.as_ref())
        .collect::<Vec<Option<&wgpu::BindGroupLayout>>>();

    let pipeline_layout = ctx
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &bind_group_layouts_refs,
            immediate_size: 0,
        });

    let targets: Vec<Option<wgpu::ColorTargetState>> =
        color_targets.iter().map(|t| Some(t.clone())).collect();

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
                targets: &targets,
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
