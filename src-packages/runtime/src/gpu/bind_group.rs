use super::bind_group_layout::*;
use crate::prelude::*;
use wgpu::util::DeviceExt;

// TODO optimize and reuse bind group layouts from the pipeline creation instead of recreating them here?
// TODO cache bind groups across frames when inputs haven't changed

pub fn make_bind_group(ctx: &mut ExecutionContext, desc: &BindGroupDesc) -> Result<wgpu::BindGroup> {
    match desc {
        BindGroupDesc::UniformBuffer { node_id } => uniform_buffer_bg(ctx, node_id),
        BindGroupDesc::Texture2d(desc) => texture_2d_bg(ctx, desc),
    }
}

fn uniform_buffer_bg(
    ctx: &ExecutionContext,
    node_id: &RuntimeNodeId,
) -> Result<wgpu::BindGroup> {
    let node_idx = *ctx
        .id_to_index
        .get(node_id)
        .ok_or_else(|| format!("Uniform buffer node {node_id:?} not found in id_to_index map"))?;
    let node_output = ctx
        .node_outputs
        .get(&node_idx)
        .ok_or_else(|| format!("Output for uniform buffer node {node_id:?} not found in cache"))?;
    let RuntimeData::UniformBuffer(uniform_buffer_data) = &node_output.data else {
        return Err(format!("Uniform buffer node {node_id:?} output is not a UniformBuffer").into());
    };

    let layout = make_bind_group_layout(ctx.wgpu, &BindGroupLayoutDesc::UniformBuffer);
    let bind_group = ctx
        .wgpu
        .device
        .create_bind_group(&wgpu::BindGroupDescriptor {
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer_data.buffer.as_entire_binding(),
            }],
            label: Some("ubo_bind_group"),
        });

    Ok(bind_group)
}

// TODO maybe we don't create bind groups immediately, we create them on the fly with the current texture (eg which of the two textures of the DoubleBufferend is the current one)
fn texture_2d_bg(ctx: &mut ExecutionContext, desc: &Texture2dDesc) -> Result<wgpu::BindGroup> {
    let texture = match &desc.source {
        Texture2dSourceDesc::RuntimeNode { id } => {
            // TODO implement fmt::Display for all ID types?
            let node_idx = *ctx
                .id_to_index
                .get(id)
                .ok_or_else(|| format!("Node {id:?} not found in id_to_index map"))?;
            let node_output = ctx
                .node_outputs
                .get_mut(&node_idx)
                .ok_or_else(|| format!("Output for node {id:?} not found in cache"))?;

            let RuntimeData::Image(image_data) = &mut node_output.data else {
                return Err(format!("Texture2D bind group expects an Image node output, got something else for node {id:?}").into());
            };
            image_data.as_gpu_texture(ctx.wgpu, ctx.texture_pool).clone()
        }
        Texture2dSourceDesc::PingPongRead { resource_id } => {
            let ping_pong = ctx.resource_store.ping_pong(resource_id)?;
            let format = ping_pong.format();
            let maybe_texture = ping_pong.read_texture().cloned();
            // Release borrow on ctx.resource_store before accessing ctx.texture_pool
            match maybe_texture {
                Some(texture) => texture,
                None => {
                    // First frame: not yet written to. Provide a 1x1 placeholder.
                    ctx.texture_pool.acquire(
                        &ctx.wgpu.device,
                        &crate::gpu::texture_pool::TextureSpec {
                            size: ImageSize {
                                width: 1,
                                height: 1,
                            },
                            format,
                            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::TEXTURE_BINDING,
                        },
                    )
                }
            }
        }
    };

    let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let sampler = ctx.wgpu.device.create_sampler(&wgpu::SamplerDescriptor {
        // TODO this should be configurable
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: wgpu::FilterMode::Nearest,
        ..Default::default()
    });

    let uniform_buffer =
        ctx.wgpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("UBO Buffer"), // TODO
                contents: bytemuck::cast_slice(&[
                    texture.width() as f32,
                    texture.height() as f32,
                ]),
                usage: wgpu::BufferUsages::UNIFORM, /* | wgpu::BufferUsages::COPY_DST no need for this for now since the image never changes */
            });

    let bind_group_layout = make_bind_group_layout(ctx.wgpu, &BindGroupLayoutDesc::Texture2D);
    let bind_group =
        ctx.wgpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                layout: &bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&texture_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: uniform_buffer.as_entire_binding(),
                    },
                ],
                label: Some("diffuse_bind_group"), // TODO
            });

    Ok(bind_group)
}
