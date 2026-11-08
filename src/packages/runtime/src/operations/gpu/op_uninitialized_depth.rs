use crate::prelude::*;

#[derive(Debug, Clone, Hash)]
pub struct OpUninitializedDepth {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

impl OpUninitializedDepth {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.size.from]
    }
}

impl Execute for OpUninitializedDepth {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("UninitializedDepth")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<Execution> {
        let size = ctx.resolve(&self.size)?.0;
        let texture = ctx.acquire_texture(&uninitialized_depth_spec(size, self.format))?;
        Ok(Execution::Ready(vec![Data::Image(ImageData::from_gpu(
            ctx.output_key(0),
            texture,
            ColorSpace::LinearRgb,
        ))]))
    }
}

/// The texture an `OpUninitializedDepth` acquires.
pub(crate) fn uninitialized_depth_spec(
    size: ImageSize,
    format: wgpu::TextureFormat,
) -> TextureSpec {
    TextureSpec {
        size,
        format,
        // COPY_SRC/COPY_DST so `ImageData::into_writable` can copy a shared depth
        // buffer via `copy_texture_to_texture` (depth formats can't blit).
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        mip_level_count: 1,
    }
}
