use crate::prelude::*;

#[derive(Debug, Clone, Hash)]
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
        let size = ctx.resolve(&self.size)?.0;

        let texture = ctx.acquire_texture(&TextureSpec {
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
        })?;

        Ok(vec![Data::Image(ImageData::from_gpu(
            ctx.output_key(0),
            texture,
            ColorSpace::LinearRgb,
        ))])
    }
}
