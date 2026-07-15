use crate::gpu::texture_pool::TextureSpec;
use crate::prelude::*;
use values::prelude::Value;

#[derive(Debug, Clone)]
pub struct OpInitTextureDesc {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<dtype::ImageSize>,
}

impl OpInitTextureDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.size.from]
    }
}

pub type OpInitTexture = OpInitTextureDesc;

impl Operation for OpInitTextureDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("InitTexture")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let size = {
            let value = ctx.resolve_value(self.size.from)?;
            let Value::ImageSize(size) = value else {
                return Err(format!(
                    "InitTexture size pin fed by non-ImageSize value {value:?} (compiler bug)"
                )
                .into());
            };
            size.0
        };

        let texture = ctx.texture_pool.acquire(
            &ctx.wgpu.device,
            &TextureSpec {
                size,
                format: self.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                mip_level_count: 1,
            },
        );

        // Clear the texture to black/transparent since it comes from the pool and could contain garbage.
        {
            let mut encoder = ctx
                .wgpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("InitTexture Clear"),
                });
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("InitTexture Clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &texture.create_view(&wgpu::TextureViewDescriptor {
                        base_mip_level: 0,
                        mip_level_count: Some(1),
                        ..Default::default()
                    }),
                    depth_slice: None,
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
                multiview_mask: None,
            });
            ctx.wgpu.queue.submit([encoder.finish()]);
        }

        Ok(Data::Image(ImageData::from_gpu(
            texture,
            ColorSpace::LinearRgb,
            DataOwnership::WontChange,
        )))
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
