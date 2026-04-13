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
        let filter = tex_desc.filter;
        samplers.push(ctx.wgpu.device.create_sampler(&wgpu::SamplerDescriptor {
            // TODO this should be configurable
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: filter,
            min_filter: filter,
            mipmap_filter: match filter {
                wgpu::FilterMode::Nearest => wgpu::MipmapFilterMode::Nearest,
                wgpu::FilterMode::Linear => wgpu::MipmapFilterMode::Linear,
            },
            anisotropy_clamp: if filter == wgpu::FilterMode::Nearest {
                1
            } else {
                16
            },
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
            let node_output = ctx.node_outputs[index.0]
                .as_mut()
                .ok_or_else(|| format!("Output for node {index:?} not found in cache"))?;
            match &mut node_output.data {
                RuntimeData::Image(image_data) => {
                    image_data.as_gpu_texture(ctx.wgpu, ctx.texture_pool, ctx.mipmap_generator)
                }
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
            let ping_pong = ctx.resource_store.ping_pong(resource_index)?;
            match ping_pong.read_texture().cloned() {
                Some(texture) => Ok(texture),
                None => {
                    // First frame: not yet written to. Use a transparent placeholder texture
                    ctx.image_library
                        .get_flat_color(0., 0., 0., 0.)
                        .as_gpu_texture(ctx.wgpu, ctx.texture_pool, ctx.mipmap_generator)
                }
            }
        }
        Texture2dSourceDesc::FlatColor { r, g, b, a } => ctx
            .image_library
            .get_flat_color(*r, *g, *b, *a)
            .as_gpu_texture(ctx.wgpu, ctx.texture_pool, ctx.mipmap_generator),
        Texture2dSourceDesc::InputPin { pin_index } => {
            let pin = ctx.input_pins.get(*pin_index).ok_or_else(|| {
                format!(
                    "InputPin {pin_index} not provided (graph has {} pins).",
                    ctx.input_pins.len()
                )
            })?;
            match &pin.data {
                RuntimeData::Image(image_data) => {
                    // Clone to get mutable access for lazy GPU upload
                    let mut image_data = image_data.clone();
                    image_data.as_gpu_texture(ctx.wgpu, ctx.texture_pool, ctx.mipmap_generator)
                }
                other => {
                    Err(format!("InputPin {pin_index} expects Image data, got {other:?}").into())
                }
            }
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
