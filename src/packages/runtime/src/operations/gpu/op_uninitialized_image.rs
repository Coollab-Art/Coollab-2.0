use crate::image_data::with_render_usage_where_supported;
use crate::prelude::*;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpUninitializedImage {
    pub label: Option<String>,
    /// What its pixels hold.
    pub encoding: Encoding,
    /// How they are stored: `texture_format_of(encoding)`, or its `*Srgb`
    /// view, for a pass the hardware encodes into.
    pub format: wgpu::TextureFormat,
    /// What it is written through beyond what every image allows (sampling,
    /// copies, rendering): `STORAGE_BINDING` for a compute pass's target.
    pub extra_usage: wgpu::TextureUsages,
    pub size: InputPin<DtyImageSize>,
}

impl Execute for OpUninitializedImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let size = ctx.resolve(&self.size)?.0;
        let texture = ctx.acquire_texture(&uninitialized_image_spec(
            size,
            self.format,
            self.extra_usage,
            ctx.shared.gpu.device.features(),
        ))?;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(
            ImageData::from_gpu(ctx.output_key(0), texture, self.encoding),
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
        config_key: |op, _| Ok(Key::of(op)),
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
