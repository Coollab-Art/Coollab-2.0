use super::bind_group_layout::*;
use crate::prelude::*;
use wgpu::{Texture, util::DeviceExt};

// TODO share uniform buffers between passes? For example most of them need Time, Render Size, etc.
// TODO optimize and don't recreate the buffers / textures every frame
// TODO optimize and reuse bind group layouts from the pipeline creation instead if recreating them here?

pub fn make_bind_group(
    ctx: &RuntimeContextHandle,
    render_size: ImageSize,
    desc: BindGroupDesc,
) -> Result<wgpu::BindGroup> {
    match &desc {
        BindGroupDesc::UniformBuffer(desc) => uniform_buffer_bg(ctx, render_size, desc),
        BindGroupDesc::Texture2d(desc) => texture_2d_bg(ctx, render_size, desc),
    }
}

// pub enum BindGroupContent {
//     UniformBuffer {
//         buffer: wgpu::Buffer,
//         sources: Vec<UniformDesc>,
//     },
//     Texture2D {
//         // NB: These variables don't need to be used, they are just here to keep the resources alive
//         _texture: wgpu::Texture,
//         _sampler: wgpu::Sampler, // TODO don't store it here, but in a SamplerLibrary
//         _view: wgpu::TextureView,
//         _uniform_buffer: wgpu::Buffer, // To store width and height
//     },
// }

fn uniform_buffer_bg(
    ctx: &RuntimeContextHandle,
    render_size: ImageSize,
    desc: &UniformBufferDesc,
) -> Result<wgpu::BindGroup> {
    // TODO only init buffer size, no need to upload data right now
    let blackboard = ctx.lock_blackboard();
    let internal_variables = ctx.lock_internal_variables();
    let wgpu_ctx = ctx.lock_wgpu();
    let wgpu_ctx = &*wgpu_ctx;

    let buffer_data = vec![0u8; desc.size as usize];
    let buffer = wgpu_ctx
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("UBO Buffer"), // TODO all the Desc structs should have a label, that will be assigned to the GPU object, and will also help debugging on the CPU
            contents: &buffer_data,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

    let mut buffer_data = Vec::<u8>::new();
    // TODO only set the variables if they changed, and instead of updating the whole buffer, just update the one var that changed, no need to recreate the whole buffer CPU-side
    for uniform in &desc.uniforms {
        // Check if we need some padding
        assert!(uniform.offset as usize >= buffer_data.len());
        let delta = uniform.offset as usize - buffer_data.len();
        buffer_data.extend_from_slice(&vec![0u8; delta]);
        //
        match &uniform.source {
            UniformSourceDesc::BlackboardVariable { id } => buffer_data.extend_from_slice(
                blackboard
                    .get(id)
                    .ok_or(format!("Variable {id} not found"))?
                    .content
                    .as_bytes(),
            ),
            UniformSourceDesc::RuntimeInternalVariable { id } => buffer_data.extend_from_slice(
                internal_variables
                    .get(id)
                    .ok_or(format!("Internal Variable {id} not found"))?
                    .content
                    .as_bytes(),
            ),
            UniformSourceDesc::RenderSize => {
                let size_as_f32 = [render_size.width as f32, render_size.height as f32];
                buffer_data.extend_from_slice(bytemuck::cast_slice(&size_as_f32));
            }
            UniformSourceDesc::RuntimeNode { id } => panic!(""),
            UniformSourceDesc::PassIndex => panic!(""),
        };
    }

    wgpu_ctx.queue.write_buffer(
        // TODO use a staging buffer (https://sotrh.github.io/learn-wgpu/beginner/tutorial6-uniforms/#a-controller-for-our-camera)
        &buffer,
        0,
        &buffer_data,
    );

    let layout = make_bind_group_layout(wgpu_ctx, &BindGroupLayoutDesc::UniformBuffer);
    let bind_group = wgpu_ctx
        .device
        .create_bind_group(&wgpu::BindGroupDescriptor {
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
            label: Some("ubo_bind_group"), // TODO
        });

    Ok(bind_group)
}

// TODO maybe we don't create bind groups immediately, we create them on the fly with the current texture (eg which of the two textures of the DoubleBufferend is the current one)
fn texture_2d_bg(
    ctx: &RuntimeContextHandle,
    render_size: ImageSize,
    desc: &Texture2dDesc,
) -> Result<wgpu::BindGroup> {
    let graph = ctx.lock_graph();
    match &desc.source {
        Texture2dSourceDesc::RuntimeNode { id } => {
            let node_data = {
                let node =  graph
                .get(id)
                .ok_or(format!("Node {id:?} not found"))? // TODO implement fmt::Display for all ID types?
                ;
                let node = node.lock().unwrap();
                node.execute(ctx, render_size)
            };
            let wgpu_ctx = ctx.lock_wgpu();
            let texture = node_data.convert_to_gpu_texture_2d(&wgpu_ctx);
            let texture_view = texture
                .0
                .create_view(&wgpu::TextureViewDescriptor::default());
            let sampler = wgpu_ctx.device.create_sampler(&wgpu::SamplerDescriptor {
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
                          wgpu_ctx.  device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                label: Some("UBO Buffer"), // TODO
                                contents: bytemuck::cast_slice(&[
                                    texture.0.width() as f32,
                                    texture.0.height() as f32,
                                ]),
                                usage: wgpu::BufferUsages::UNIFORM /*| wgpu::BufferUsages::COPY_DST no need for this for now since the image never changes */,
                            });

            let bind_group_layout =
                make_bind_group_layout(&wgpu_ctx, &BindGroupLayoutDesc::Texture2D);
            let bind_group = wgpu_ctx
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
    }
}
