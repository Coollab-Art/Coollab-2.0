use crate::prelude::*;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpUninitializedDepth {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

impl Execute for OpUninitializedDepth {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let size = ctx.resolve(&self.size)?.0;
        let texture = ctx.acquire_texture(&uninitialized_depth_spec(size, self.format))?;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(
            ImageData::from_gpu(ctx.output_key(0), texture, depth_encoding(self.format)?),
        )]))
    }
}

impl OpTraits for OpUninitializedDepth {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// What a depth texture of `format` holds: 16-bit unorm, or what a shader
/// reads as a float.
fn depth_encoding(format: wgpu::TextureFormat) -> Result<Encoding> {
    Ok(match format {
        wgpu::TextureFormat::Depth16Unorm => Encoding::Depth(DepthWidth::U16),
        wgpu::TextureFormat::Depth32Float | wgpu::TextureFormat::Depth32FloatStencil8 => {
            Encoding::Depth(DepthWidth::F32)
        }
        format => return Err(unsupported_error!("a depth texture stored as {format:?}")),
    })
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
