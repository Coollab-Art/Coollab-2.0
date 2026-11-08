use crate::prelude::*;

#[derive(Debug, Clone, Hash)]
pub struct OpUninitializedImage {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    /// What it is written through beyond what every image allows (sampling,
    /// copies, rendering): `STORAGE_BINDING` for a compute pass's target.
    pub usage: wgpu::TextureUsages,
    pub size: InputPin<DtyImageSize>,
}

impl OpUninitializedImage {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.size.from]
    }
}

impl Execute for OpUninitializedImage {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("UninitializedImage")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let size = ctx.resolve(&self.size)?.0;
        let texture = ctx.acquire_texture(&uninitialized_image_spec(size, self.format, self.usage))?;
        Ok(vec![Data::Image(ImageData::from_gpu(
            ctx.output_key(0),
            texture,
            ColorSpace::LinearRgb,
        ))])
    }
}

/// The texture an `OpUninitializedImage` acquires.
pub(crate) fn uninitialized_image_spec(
    size: ImageSize,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> TextureSpec {
    TextureSpec {
        size,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST
            | usage,
        // Mipmapped so downstream passes that sample this image (after a
        // render pass wrote into it and regenerated the mips) get proper
        // filtering.
        mip_level_count: max_mip_levels(size),
    }
}
