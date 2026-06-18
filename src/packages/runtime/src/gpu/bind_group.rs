use crate::prelude::*;

// TODO(GPU) cache bind groups across frames when inputs haven't changed

/// Build a `wgpu::BindGroup` from a `BindGroupDesc`, resolving each entry's
/// input pin via the context (texture/uniform-buffer producers). See
/// `85-IrGraph and OpList.md`.
pub fn make_bind_group(
    ctx: &mut GpuContext,
    layout: &wgpu::BindGroupLayout,
    desc: &BindGroupDesc,
) -> Result<wgpu::BindGroup> {
    // Phase 1: resolve textures (needs &mut ctx for lazy CPU->GPU conversion) and
    // uniform buffers, into owned values that outlive the bind-group entries.
    let mut resolved_textures: Vec<(PooledTexture, wgpu::FilterMode)> = Vec::new();
    for entry in &desc.entries {
        if let BindGroupEntryDesc::Texture2d(tex_desc) = entry {
            let texture = ctx.resolve_image(tex_desc.source.from)?;
            resolved_textures.push((texture, tex_desc.filter));
        }
    }
    let mut resolved_uniform_buffers: Vec<wgpu::Buffer> = Vec::new();
    for entry in &desc.entries {
        if let BindGroupEntryDesc::UniformBuffer(pin) = entry {
            resolved_uniform_buffers.push(ctx.resolve_uniform_buffer(pin.from)?);
        }
    }

    // Phase 2: build bind group entries. Samplers are reused across frames via
    // SamplerCache; per-texture size UBOs are owned by the PooledTexture itself.
    let mut texture_views: Vec<wgpu::TextureView> = Vec::new();
    let mut samplers: Vec<Arc<wgpu::Sampler>> = Vec::new();
    let mut size_buffers: Vec<wgpu::Buffer> = Vec::new();
    for (texture, filter) in &resolved_textures {
        texture_views.push(texture.create_view(&wgpu::TextureViewDescriptor::default()));
        samplers.push(ctx.sampler_cache.get_or_create(&ctx.wgpu.device, *filter));
        size_buffers.push(texture.size_uniform_buffer(&ctx.wgpu.device));
    }

    let mut bind_group_entries: Vec<wgpu::BindGroupEntry> = Vec::new();
    let mut binding = 0u32;
    let mut texture_index = 0usize;
    let mut uniform_index = 0usize;
    for entry_desc in &desc.entries {
        match entry_desc {
            BindGroupEntryDesc::UniformBuffer(_) => {
                bind_group_entries.push(wgpu::BindGroupEntry {
                    binding,
                    resource: resolved_uniform_buffers[uniform_index].as_entire_binding(),
                });
                uniform_index += 1;
                binding += 1;
            }
            BindGroupEntryDesc::Texture2d(_) => {
                bind_group_entries.push(wgpu::BindGroupEntry {
                    binding,
                    resource: wgpu::BindingResource::TextureView(&texture_views[texture_index]),
                });
                bind_group_entries.push(wgpu::BindGroupEntry {
                    binding: binding + 1,
                    resource: wgpu::BindingResource::Sampler(&samplers[texture_index]),
                });
                bind_group_entries.push(wgpu::BindGroupEntry {
                    binding: binding + 2,
                    resource: size_buffers[texture_index].as_entire_binding(),
                });
                texture_index += 1;
                binding += 3;
            }
        }
    }

    let bind_group = ctx
        .wgpu
        .device
        .create_bind_group(&wgpu::BindGroupDescriptor {
            layout,
            entries: &bind_group_entries,
            label: None,
        });

    Ok(bind_group)
}
