use crate::image_data::with_render_usage_where_supported;
use crate::prelude::*;
use slots::prelude::ImageEncodingValue;
use std::hash::Hash;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpUninitializedImage {
    /// What its pixels hold and how; its texture's format follows it
    /// (`texture_format_of`).
    #[input_pins]
    pub encoding: EncodingSource,
    /// What it is written through beyond what every image allows (sampling,
    /// copies, rendering): `STORAGE_BINDING` for a compute pass's target.
    pub extra_usage: wgpu::TextureUsages,
    pub size: InputPin<DtyImageSize>,
}

/// What an op takes known when compiling, or only at runtime from the
/// stored encoding a pin gives.
#[derive(Debug, Clone, Hash, InputPins)]
pub enum FixedOrFromPin<T: Hash> {
    Fixed(T),
    FromPin(InputPin<DtyImageEncoding>),
}

/// An image's encoding and format, as an op takes it.
pub type EncodingSource = FixedOrFromPin<Stored>;

impl<T: Hash + Copy> FixedOrFromPin<T> {
    /// Its value, the stored encoding its pin gives made one by
    /// `from_stored`.
    #[track_caller]
    pub fn resolve(
        &self,
        ctx: &mut GpuContext,
        from_stored: impl FnOnce(Stored) -> Result<T>,
    ) -> Result<T> {
        match self {
            FixedOrFromPin::Fixed(value) => Ok(*value),
            FixedOrFromPin::FromPin(pin) => from_stored(stored_from_pin(pin, ctx)?),
        }
    }
}

/// The stored encoding `pin` gives.
#[track_caller]
pub(crate) fn stored_from_pin(
    pin: &InputPin<DtyImageEncoding>,
    ctx: &mut GpuContext,
) -> Result<Stored> {
    let ImageEncodingValue(stored) = ctx.resolve(pin)?;
    Ok(stored)
}

impl Execute for OpUninitializedImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let size = ctx.resolve(&self.size)?.0;
        let stored = self.encoding.resolve(ctx, Ok)?;
        let texture = ctx.acquire_texture(&uninitialized_image_spec(
            size,
            texture_format_of(stored.value_type(), &stored.format())?,
            self.extra_usage,
            ctx.shared.gpu.device.features(),
        ))?;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(
            ImageData::from_gpu(ctx.output_key(0), texture, stored),
        )]))
    }
}

impl OpTraits for OpUninitializedImage {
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
