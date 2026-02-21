use crate::gpu::{bind_group::*, fullscreen_pipeline::*};
use crate::prelude::*;
use runtime_desc::prelude::*;

#[derive(Debug)]
pub struct RtnFullscreenShader {
    pipeline: wgpu::RenderPipeline,
    bind_groups_desc: Vec<BindGroupDesc>,
    // passes: Vec<RenderTargetId>,
    // internal_render_targets: Vec,
    // output_texture: Option<wgpu::Texture>, // TODO the caching of the RuntimeData should be handled outside of the nodes
}

// struct FullscreenShaderPass{
//     render_to: ,
// }

impl RtnFullscreenShader {
    pub fn new(ctx: &WgpuContext, desc: &RtnFullscreenShaderDesc) -> Self {
        let pipeline = make_fullscreen_pipeline(
            ctx,
            &wgpu::TextureFormat::Rgba8Unorm, // TODO this choice of format is duplicated from creating the texture, should refactor
            &desc.pipeline,
        ); // TODO should the swapchain_format be part of the ctx?

        Self {
            pipeline,
            bind_groups_desc: desc.bind_groups.clone(),
        }
    }

    // TODO don't recreate the texture every frame
    fn create_texture(&self, ctx: &WgpuContext, size: ImageSize) -> wgpu::Texture {
        let w = size.width;
        let h = size.height;
        // let output_texture_dirty = match &self.output_texture {
        //     None => true,
        //     Some(tex) => tex.width() != w || tex.height() != h,
        // };
        // if !output_texture_dirty {
        //     return;
        // }
        ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ISF output texture"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    }

    fn render(
        &self,
        ctx: &RuntimeContextHandle,
        encoder: &mut wgpu::CommandEncoder,
        render_size: ImageSize,
    ) -> Result<wgpu::Texture> {
        // for pass in self.passes{
        let wgpu_ctx = ctx.lock_wgpu();
        let texture = self.create_texture(&wgpu_ctx, render_size);
        drop(wgpu_ctx);
        let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("IsfScene"), // TODO use the name of the RuntimeNode
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &texture.create_view(&Default::default()),
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.,
                        g: 0.,
                        b: 0.,
                        a: 0.,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });

        render_pass.set_pipeline(&self.pipeline);
        let mut index = 0;
        for bind_group_desc in &self.bind_groups_desc {
            let bind_group = make_bind_group(ctx, render_size, bind_group_desc.clone())?;
            render_pass.set_bind_group(index, &bind_group, &[]);
            index += 1;
        }
        render_pass.draw(0..3, 0..1);

        Ok(texture)
    }
}

impl RuntimeNode for RtnFullscreenShader {
    #[instrument]
    fn execute(&self, ctx: &RuntimeContextHandle, render_size: ImageSize) -> RuntimeData {
        // TODO we should not need to create a new encoder for each node, we can reuse the same encoder for all the nodes in the graph and then submit it at the end of the execution of the graph
        let wgpu_ctx = ctx.lock_wgpu();
        let wgpu_ctx = &*wgpu_ctx;

        let mut encoder = wgpu_ctx // TODO we could reuse the encoder if several RuntimeNodes in a row all use the GPU
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("RtnFullscreenShader encoder"),
            });
        // self.update_output_texture_ifn(ctx.wgpu, ctx.render_size); // TODO the size should be an input of the node, or maybe we can use the size of the first input texture if it exists
        let texture = self.render(ctx, &mut encoder, render_size).unwrap();
        wgpu_ctx.queue.submit([encoder.finish()]);
        RuntimeData::GpuTexture2d(GpuTexture2d(texture))
    }
    // fn update_outputs(inputs: &[&RuntimeNode], outputs: &[&mut RtnOutput]) -> bool {
    //     let mut needs_to_update = false;
    //     for input in inputs {
    //         if input.update_outputs() {
    //             needs_to_update = true;
    //         }
    //     }
    //     if !needs_to_update {
    //         return false;
    //     }

    //     return true;
    // }
}
