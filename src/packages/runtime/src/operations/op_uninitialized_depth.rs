use crate::gpu::texture_pool::TextureSpec;
use crate::prelude::*;
use values::prelude::Value;

#[derive(Debug, Clone)]
pub struct OpUninitializedDepthDesc {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

impl OpUninitializedDepthDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.size.from]
    }
}

pub type OpUninitializedDepth = OpUninitializedDepthDesc;

impl Operation for OpUninitializedDepthDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("UninitializedDepth")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let size = {
            let value = ctx.resolve_value(self.size.from)?;
            let Value::ImageSize(size) = value else {
                return Err(format!(
                    "UninitializedDepth size pin fed by non-ImageSize value {value:?} (compiler bug)"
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
                // COPY_SRC/COPY_DST so `ImageData::deep_copy` can duplicate a depth
                // buffer via `copy_texture_to_texture` (depth formats can't blit).
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                mip_level_count: 1,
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
