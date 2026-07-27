use crate::gpu::texture_pool::{TextureSpec, max_mip_levels};
use crate::prelude::*;
use values::prelude::Value;

#[derive(Debug, Clone)]
pub struct OpUninitializedImageDesc {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

impl OpUninitializedImageDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.size.from]
    }
}

pub type OpUninitializedImage = OpUninitializedImageDesc;

impl Operation for OpUninitializedImageDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("UninitializedImage")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let size = {
            let value = ctx.resolve_value(self.size.from)?;
            let Value::ImageSize(size) = value else {
                return Err(format!(
                    "UninitializedImage size pin fed by non-ImageSize value {value:?} (compiler bug)"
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
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                // Mipmapped so downstream passes that sample this image (after a
                // render pass wrote into it and regenerated the mips) get proper
                // filtering.
                mip_level_count: max_mip_levels(size),
            },
        );

        Ok(vec![Data::Image(ImageData::from_gpu(
            texture,
            ColorSpace::LinearRgb,
        ))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
