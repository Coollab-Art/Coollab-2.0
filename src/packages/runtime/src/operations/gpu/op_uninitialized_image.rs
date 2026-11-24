use crate::image_data::with_render_usage_where_supported;
use crate::prelude::*;
use slots::prelude::ImageEncodingValue;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpUninitializedImage {
    /// What its pixels hold; its texture's format follows it
    /// (`texture_format_of`).
    #[input_pins]
    pub encoding: EncodingSource,
    /// What it is written through beyond what every image allows (sampling,
    /// copies, rendering): `STORAGE_BINDING` for a compute pass's target.
    pub extra_usage: wgpu::TextureUsages,
    pub size: InputPin<DtyImageSize>,
}

/// An image's encoding, as an op takes it: known when compiling, or only at
/// runtime, from a pin.
#[derive(Debug, Clone, Hash, InputPins)]
pub enum EncodingSource {
    Fixed(Encoding),
    FromPin(InputPin<DtyImageEncoding>),
}

impl EncodingSource {
    #[track_caller]
    pub fn resolve(&self, ctx: &mut GpuContext) -> Result<Encoding> {
        match self {
            EncodingSource::Fixed(encoding) => Ok(*encoding),
            EncodingSource::FromPin(pin) => encoding_from_pin(pin, ctx),
        }
    }
}

/// The encoding `pin` gives: the runtime side of an encoding or a format
/// taken from a pin (`EncodingSource::FromPin`, `TargetFormat::FromPin`).
#[track_caller]
pub(crate) fn encoding_from_pin(
    pin: &InputPin<DtyImageEncoding>,
    ctx: &mut GpuContext,
) -> Result<Encoding> {
    let ImageEncodingValue(encoding) = ctx.resolve(pin)?;
    Ok(encoding)
}

impl Execute for OpUninitializedImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let size = ctx.resolve(&self.size)?.0;
        let encoding = self.encoding.resolve(ctx)?;
        let texture = ctx.acquire_texture(&uninitialized_image_spec(
            size,
            texture_format_of(&encoding)?,
            self.extra_usage,
            ctx.shared.gpu.device.features(),
        ))?;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(
            ImageData::from_gpu(ctx.output_key(0), texture, encoding),
        )]))
    }
}

impl OpTraits for OpUninitializedImage {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// The texture an `OpUninitializedImage` acquires. Rendering is allowed only
/// for a format that supports it (`with_render_usage_where_supported`).
pub(crate) fn uninitialized_image_spec(
    size: ImageSize,
    format: wgpu::TextureFormat,
    extra_usage: wgpu::TextureUsages,
    features: wgpu::Features,
) -> TextureSpec {
    with_render_usage_where_supported(
        TextureSpec {
            size,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST
                | extra_usage,
            mip_level_count: 1,
        },
        features,
    )
}
