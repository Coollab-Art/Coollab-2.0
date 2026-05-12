use crate::prelude::*;

// TODO(GPU) cache bind groups across frames when inputs haven't changed

pub fn make_bind_group(
    ctx: &mut ExecutionContext,
    layout: &wgpu::BindGroupLayout,
    desc: &BindGroupDesc,
) -> Result<wgpu::BindGroup> {
    // Phase 1: Resolve all textures to PooledTexture (needs &mut ctx for lazy CPU->GPU conversion)
    let resolved_textures = resolve_textures(ctx, desc)?;

    // Phase 2: Build bind group entries. Samplers are reused across frames via
    // SamplerCache; per-texture size UBOs are owned by the PooledTexture itself.
    let mut bind_group_entries: Vec<wgpu::BindGroupEntry> = Vec::new();
    let mut texture_views: Vec<wgpu::TextureView> = Vec::new();
    let mut samplers: Vec<Arc<wgpu::Sampler>> = Vec::new();
    let mut size_buffers: Vec<wgpu::Buffer> = Vec::new();

    let texture_descs: Vec<_> = desc
        .entries
        .iter()
        .filter_map(|e| match e {
            BindGroupEntryDesc::Texture2d(tex_desc) => Some(tex_desc),
            _ => None,
        })
        .collect();
    for (texture, tex_desc) in resolved_textures.iter().zip(texture_descs.iter()) {
        texture_views.push(texture.create_view(&wgpu::TextureViewDescriptor::default()));
        samplers.push(
            ctx.sampler_cache
                .get_or_create(&ctx.wgpu.device, tex_desc.filter),
        );
        size_buffers.push(texture.size_uniform_buffer(&ctx.wgpu.device));
    }

    let mut binding = 0u32;
    let mut texture_index = 0usize;
    for entry_desc in &desc.entries {
        match entry_desc {
            BindGroupEntryDesc::UniformBuffer { node_index } => {
                let buffer = get_uniform_buffer(ctx, node_index)?;
                bind_group_entries.push(wgpu::BindGroupEntry {
                    binding,
                    resource: buffer.as_entire_binding(),
                });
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

/// Resolve all Texture2d entries to PooledTexture.
/// This is done first because it needs mutable access to ctx.texture_pool for GPU texture acquisition.
fn resolve_textures(
    ctx: &mut ExecutionContext,
    desc: &BindGroupDesc,
) -> Result<Vec<PooledTexture>> {
    let mut textures = Vec::new();
    for entry in &desc.entries {
        if let BindGroupEntryDesc::Texture2d(tex_desc) = entry {
            let texture = resolve_texture_source(ctx, &tex_desc.source)?;
            textures.push(texture);
        }
    }
    Ok(textures)
}

fn resolve_texture_source(
    ctx: &mut ExecutionContext,
    source: &Texture2dSourceDesc,
) -> Result<PooledTexture> {
    match source {
        Texture2dSourceDesc::RuntimeNode { index } => {
            // Clone the ImageData (cheap - Arc-shared cache) up-front to release
            // the borrow on `ctx.node_outputs` before reading other `ctx` fields.
            let image_data_clone = match &ctx.node_outputs[index.0]
                .as_ref()
                .ok_or_else(|| format!("Output for node {index:?} not found in cache"))?
                .data
            {
                RuntimeData::Image(image_data) => Some(image_data.clone()),
                _ => None,
            };
            if let Some(image_data) = image_data_clone {
                return image_data.as_gpu_texture(ctx.wgpu, ctx.texture_pool, ctx.mipmap_generator);
            }
            let node_output = ctx.node_outputs[index.0]
                .as_mut()
                .ok_or_else(|| format!("Output for node {index:?} not found in cache"))?;
            match &mut node_output.data {
                RuntimeData::Image(_) => unreachable!(), // handled above
                RuntimeData::MultiChannelBuffer(buffer_data) => {
                    buffer_data.as_gpu_texture(ctx.wgpu, ctx.texture_pool)
                }
                other => Err(format!(
                    "Texture2D bind group expects an Image or MultiChannelBuffer node output, got {other:?} for node {index:?}"
                )
                .into()),
            }
        }
        Texture2dSourceDesc::PingPongRead { resource_index } => {
            let cached = ctx
                .resource_store
                .ping_pong(resource_index)?
                .read_texture()
                .cloned();
            match cached {
                Some(texture) => Ok(texture),
                // First frame: not yet written to. Use a transparent placeholder texture
                None => ctx
                    .image_library
                    .get_flat_color(0., 0., 0., 0.)
                    .as_gpu_texture(ctx.wgpu, ctx.texture_pool, ctx.mipmap_generator),
            }
        }
        Texture2dSourceDesc::FlatColor { r, g, b, a } => ctx
            .image_library
            .get_flat_color(*r, *g, *b, *a)
            .as_gpu_texture(ctx.wgpu, ctx.texture_pool, ctx.mipmap_generator),
        Texture2dSourceDesc::InputPin { pin_index } => {
            // Clone the ImageData up-front (cheap - Arc-shared) to release the
            // borrow on `ctx.input_pins` before reading other `ctx` fields.
            let pin_count = ctx.input_pins.len();
            let pin_data = match ctx.input_pins.get(*pin_index) {
                Some(pin) => match &pin.data {
                    RuntimeData::Image(image_data) => Ok(image_data.clone()),
                    other => Err(format!(
                        "InputPin {pin_index} expects Image data, got {other:?}"
                    )),
                },
                None => Err(format!(
                    "InputPin {pin_index} not provided (graph has {pin_count} pins)."
                )),
            };
            pin_data?.as_gpu_texture(ctx.wgpu, ctx.texture_pool, ctx.mipmap_generator)
        }
    }
}

fn get_uniform_buffer<'a>(
    ctx: &'a ExecutionContext,
    node_index: &RuntimeNodeIndex,
) -> Result<&'a wgpu::Buffer> {
    let node_output = ctx.node_outputs[node_index.0].as_ref().ok_or_else(|| {
        format!("Output for uniform buffer node {node_index:?} not found in cache")
    })?;
    let RuntimeData::UniformBuffer(uniform_buffer_data) = &node_output.data else {
        return Err(
            format!("Uniform buffer node {node_index:?} output is not a UniformBuffer").into(),
        );
    };
    Ok(&uniform_buffer_data.buffer)
}
