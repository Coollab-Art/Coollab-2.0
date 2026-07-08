use crate::gpu::texture_pool::{max_mip_levels, TextureSpec};
use crate::prelude::*;
use values::prelude::Value;

#[derive(Debug, Clone)]
pub struct OpInitDepthDesc {
    pub label: Option<String>,
    pub size: InputPin<dtype::ImageSize>,
}

impl OpInitDepthDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.size.from]
    }
}

pub type OpInitDepth = OpInitDepthDesc;

impl Operation for OpInitDepthDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("InitDepth")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let size = {
            let value = ctx.resolve_value(self.size.from)?;
            let Value::ImageSize(size) = value else {
                return Err(format!(
                    "InitDepth size pin fed by non-ImageSize value {value:?} (compiler bug)"
                )
                .into());
            };
            size.0
        };

        let texture = ctx.texture_pool.acquire(
            &ctx.wgpu.device,
            &TextureSpec {
                size,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                mip_level_count: max_mip_levels(size),
            },
        );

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
