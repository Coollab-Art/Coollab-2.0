use crate::prelude::*;

/// Uploads a multi-channel buffer (one row per channel, e.g. audio) to an
/// `R32Float` texture so it can bind as an image: `width = num_samples`,
/// `height = num_channels`. Raw values are uploaded as-is; any ISF-specific
/// transforms (centering, RGBA replication) happen in the shader sampling
/// functions the compiler generates. See `56-ISF Audio.md` and
/// `111-Audio as Image Node.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpMultiChannelBufferToImage {
    pub label: Option<String>,
    pub buffer: InputPin<DtyMultiChannelBuffer>,
}

impl Execute for OpMultiChannelBufferToImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let buffer = ctx.resolve(&self.buffer)?;

        // TODO(Audio) the samples-as-width / channels-as-height layout is fixed for
        // now (matches ISF). Make it a config field on the op when a use case
        // wants a different layout (one row, interleaved, transposed, ...).
        let (width, height) = (buffer.num_samples(), buffer.num_channels());
        let size = ImageSize::new(width, height)
            .context("the multi-channel audio buffer has no data to make an image of")
            .fix("give the audio nodes a sample count above 0")?;

        let texture = ctx.acquire_texture(&TextureSpec {
            size,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            mip_level_count: 1,
        })?;

        let bytes_per_row = width as usize * 4; // 1 channel (R) * 4 bytes (f32)
        // One row per channel, all of one length (`MultiChannelBufferData::new`).
        let pixel_data: Vec<u8> = buffer
            .into_channels()
            .iter()
            .flat_map(|channel| bytemuck::cast_slice::<f32, u8>(channel).iter().copied())
            .collect();

        ctx.shared
            .frame
            .write_texture(&texture, &pixel_data, bytes_per_row as u32, size)?;

        // TODO(Image) R32Float audio data isn't color - ImageData forcing a ColorSpace
        // is a model wart; LinearRgb is the least-wrong choice (no sRGB encode/decode
        // intent). Part of the broader ColorSpace refactor (ImageData should carry
        // raw/non-color formats without asserting a color space).
        Ok(ExecuteOutcome::Ready(vec![Data::Image(ImageData::from_gpu(
            ctx.output_key(0),
            texture,
            ColorSpace::LinearRgb,
        ))]))
    }
}

impl OpTraits for OpMultiChannelBufferToImage {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
