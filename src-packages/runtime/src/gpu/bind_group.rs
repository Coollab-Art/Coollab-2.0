use crate::gpu::texture_pool::*;
use crate::prelude::*;
use wgpu::util::DeviceExt;

// TODO cache bind groups across frames when inputs haven't changed

pub fn make_bind_group(
    ctx: &mut ExecutionContext,
    layout: &wgpu::BindGroupLayout,
    desc: &BindGroupDesc,
) -> Result<wgpu::BindGroup> {
    // Phase 1: Resolve all textures to PooledTexture (needs &mut ctx for lazy CPU->GPU conversion)
    let resolved_textures = resolve_textures(ctx, desc)?;

    // Phase 2: Create GPU resources and build bind group entries
    let mut bind_group_entries: Vec<wgpu::BindGroupEntry> = Vec::new();
    let mut texture_views: Vec<wgpu::TextureView> = Vec::new();
    let mut samplers: Vec<wgpu::Sampler> = Vec::new();
    let mut size_buffers: Vec<wgpu::Buffer> = Vec::new();

    // Pre-create all texture GPU resources so they're stable in memory
    for texture in &resolved_textures {
        texture_views.push(texture.create_view(&wgpu::TextureViewDescriptor::default()));
        samplers.push(ctx.wgpu.device.create_sampler(&wgpu::SamplerDescriptor {
            // TODO this should be configurable
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        }));
        // TODO we probably shouldn't recreate these buffers all the time
        size_buffers.push(
            ctx.wgpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents: bytemuck::cast_slice(&[
                        texture.width() as f32,
                        texture.height() as f32,
                    ]),
                    usage: wgpu::BufferUsages::UNIFORM,
                }),
        );
    }

    // Build wgpu::BindGroupEntry array with correct binding indices
    let mut binding = 0u32;
    let mut texture_index = 0usize;
    for entry_desc in &desc.entries {
        match entry_desc {
            BindGroupEntryDesc::UniformBuffer { node_id } => {
                let buffer = get_uniform_buffer(ctx, node_id)?;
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
/// This is done first because it may need mutable access to ctx (lazy CPU->GPU conversion).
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
        Texture2dSourceDesc::RuntimeNode { id } => {
            let node_idx = *ctx
                .id_to_index
                .get(id)
                .ok_or_else(|| format!("Node {id:?} not found in id_to_index map"))?;
            let node_output = ctx
                .node_outputs
                .get_mut(&node_idx)
                .ok_or_else(|| format!("Output for node {id:?} not found in cache"))?;
            let RuntimeData::Image(image_data) = &mut node_output.data else {
                return Err(format!(
                    "Texture2D bind group expects an Image node output, got something else for node {id:?}"
                )
                .into());
            };
            Ok(image_data
                .as_gpu_texture(ctx.wgpu, ctx.texture_pool)
                .clone())
        }
        Texture2dSourceDesc::PingPongRead { resource_id } => {
            let ping_pong = ctx.resource_store.ping_pong(resource_id)?;
            let format = ping_pong.format();
            let maybe_texture = ping_pong.read_texture().cloned();
            // Release borrow on ctx.resource_store before accessing ctx.texture_pool
            match maybe_texture {
                Some(texture) => Ok(texture),
                None => {
                    // First frame: not yet written to. Provide a 1x1 placeholder.
                    Ok(ctx.texture_pool.acquire(
                        &ctx.wgpu.device,
                        &TextureSpec {
                            size: ImageSize {
                                width: 1,
                                height: 1,
                            },
                            format,
                            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::TEXTURE_BINDING,
                        },
                    ))
                }
            }
        }
    }
}

fn get_uniform_buffer<'a>(
    ctx: &'a ExecutionContext,
    node_id: &RuntimeNodeId,
) -> Result<&'a wgpu::Buffer> {
    let node_idx = *ctx
        .id_to_index
        .get(node_id)
        .ok_or_else(|| format!("Uniform buffer node {node_id:?} not found in id_to_index map"))?;
    let node_output = ctx
        .node_outputs
        .get(&node_idx)
        .ok_or_else(|| format!("Output for uniform buffer node {node_id:?} not found in cache"))?;
    let RuntimeData::UniformBuffer(uniform_buffer_data) = &node_output.data else {
        return Err(
            format!("Uniform buffer node {node_id:?} output is not a UniformBuffer").into(),
        );
    };
    Ok(&uniform_buffer_data.buffer)
}
