use crate::gpu::texture_pool::TextureSpec;
use crate::prelude::*;

/// Uploads a multi-channel buffer (one row per channel, e.g. audio) to an
/// `R32Float` texture so it can bind as an image: `width = num_samples`,
/// `height = num_channels`. Raw values are uploaded as-is; any ISF-specific
/// transforms (centering, RGBA replication) happen in the shader sampling
/// functions the compiler generates. See `56-ISF Audio.md` and
/// `111-Audio as Image Node.md`.
#[derive(Debug, Clone)]
pub struct OpMultiChannelBufferToImageDesc {
    pub label: Option<String>,
    pub buffer: InputPin<dtype::Image>,
}

impl OpMultiChannelBufferToImageDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.buffer.from]
    }
}

pub type OpMultiChannelBufferToImage = OpMultiChannelBufferToImageDesc;

impl Operation for OpMultiChannelBufferToImageDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("MultiChannelBufferToImage")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let Data::MultiChannelBuffer(buffer) = ctx.resolve_data(self.buffer.from)? else {
            return Err(
                "MultiChannelBufferToImage: input is not a multi-channel buffer (compiler bug)"
                    .into(),
            );
        };

        // TODO(Audio) the samples-as-width / channels-as-height layout is fixed for
        // now (matches ISF). Make it a config field on the desc when a use case
        // wants a different layout (one row, interleaved, transposed, ...).
        let (width, height) = (buffer.num_samples(), buffer.num_channels());
        if width == 0 || height == 0 {
            return Err("MultiChannelBufferToImage: buffer has no data".into());
        }

        let texture = ctx.texture_pool.acquire(
            &ctx.wgpu.device,
            &TextureSpec {
                size: ImageSize { width, height },
                format: wgpu::TextureFormat::R32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                mip_level_count: 1,
            },
        );

        let bytes_per_row = width as usize * 4; // 1 channel (R) * 4 bytes (f32)
        let mut pixel_data = vec![0u8; bytes_per_row * height as usize];
        for (channel_index, channel) in buffer.into_channels().iter().enumerate() {
            let row_offset = channel_index * bytes_per_row;
            for (sample_index, &value) in channel.iter().enumerate() {
                let pixel_offset = row_offset + sample_index * 4;
                pixel_data[pixel_offset..pixel_offset + 4]
                    .copy_from_slice(bytemuck::bytes_of(&value));
            }
        }

        ctx.wgpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &pixel_data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row as u32),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        // TODO(Image) R32Float audio data isn't color - ImageData forcing a ColorSpace
        // is a model wart; LinearRgb is the least-wrong choice (no sRGB encode/decode
        // intent). Part of the broader ColorSpace refactor (ImageData should carry
        // raw/non-color formats without asserting a color space).
        Ok(Data::Image(ImageData::from_gpu(
            texture,
            ColorSpace::LinearRgb,
            DataOwnership::WontChange,
        )))
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}
