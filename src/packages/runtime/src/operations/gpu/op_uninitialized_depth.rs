use crate::prelude::*;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpUninitializedDepth {
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

impl Execute for OpUninitializedDepth {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let size = ctx.resolve(&self.size)?.0;
        let texture = ctx.acquire_texture(&uninitialized_depth_spec(size, self.format))?;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(
            ImageData::from_gpu(
                ctx.output_key(0),
                texture,
                Stored::new(Encoding::Depth, format_of_texture(self.format)?)
                    .internal_context("a depth texture's format")?,
                ImageSpan::default(),
            ),
        )]))
    }
}

impl OpTraits for OpUninitializedDepth {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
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
