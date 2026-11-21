use super::ImageContent;
use crate::counters::Counter;
use crate::gpu::frame_encoder::padded_bytes_per_row;
use crate::gpu::readback::{KeptAs, PendingReadback, ReadbackMapping, acquire_readback_buffer};
use crate::prelude::*;

impl ImageData {
    /// Returns an RGBA8 image, downloading from GPU if necessary.
    pub fn to_cpu_image_rgba8(&self, ctx: &mut FrameContext<'_>) -> Result<image::RgbaImage> {
        // Fast path: if we have CPU data, convert directly without touching the GPU
        if let ImageContent::Cpu(cpu) = &self.content {
            return Ok(cpu.0.to_rgba8());
        }

        // Slow path: download from GPU (submit + wait immediately). A browser
        // cannot wait on the GPU: it awaits `submit_readback` from a task.
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.submit_readback(ctx)?
                .wait_and_read()?
                .into_rgba_image()
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = ctx;
            // A browser build takes the asynchronous path; reaching this is
            // our bug, not a platform limit.
            Err(internal_error!(
                "a synchronous GPU readback was requested in a browser"
            ))
        }
    }

    /// Its pixels as RGBA8 on the CPU: read back from the store when an
    /// earlier readback of its key was, otherwise the frame recorded so far
    /// submitted with a readback, without waiting for it - which enables
    /// pipelined readback: submit for frame N, wait for frame N-1. The
    /// pixels read back are kept in the store under its key and the format
    /// read, for the next readback of its key, once its key is asked for in
    /// a second step (`PendingReadback`).
    pub fn submit_readback(&self, ctx: &mut FrameContext<'_>) -> Result<PendingImageReadback> {
        let size = self.size()?;
        let readback_key = self.readback_key();
        let (read_before, asked) = ctx.find_twin_and_record_ask(readback_key);
        if let Some(Data::Bytes(BytesData(pixels))) = read_before {
            return Ok(PendingImageReadback::ready(ReadbackData { pixels, size }));
        }
        let gpu_texture = self.to_gpu_texture(ctx)?; // TODO(Image) we can probably query a specific format, and then the readback would expect that specific format and not need to convert (but might still need to copy to a texture that has COPY_SRC flag, or we always add COPY_SRC to all textures if it doesn't have much of a cost (though we are trading runtime perf for speed of export which might not be a smart tradeoff))
        Ok(PendingImageReadback::in_flight(
            submit_gpu_readback(ctx, &gpu_texture)?,
            move |bytes| {
                Ok(ReadbackData {
                    pixels: Arc::new(rows_without_padding(bytes, size)?),
                    size,
                })
            },
            KeptAs::when_asked_again(
                asked,
                |read_back| Data::Bytes(BytesData(read_back.pixels.clone())),
                ctx.store.clone(),
                readback_key,
            ),
        ))
    }

    /// What the readback of its pixels as RGBA8 is kept under.
    pub(super) fn readback_key(&self) -> Key {
        Key::of(&(self.key, "cpu", wgpu::TextureFormat::Rgba8Unorm))
    }
}

/// An image's readback, not yet on the CPU.
pub type PendingImageReadback = PendingReadback<ReadbackData>;

/// Raw RGBA8 pixel data downloaded from the GPU.
pub struct ReadbackData {
    /// Shared with the store's entry, when it keeps them for the next
    /// readback of their key. A `Vec` rather than a slice: an image takes
    /// its pixels as one, without a copy while nothing else holds them -
    /// the common case, a key read back once not being kept.
    pub pixels: Arc<Vec<u8>>,
    pub size: ImageSize,
}

impl ReadbackData {
    /// Copies the pixels only while the store still shares them.
    pub fn into_rgba_image(self) -> Result<image::RgbaImage> {
        let pixels = Arc::unwrap_or_clone(self.pixels);
        image::RgbaImage::from_raw(self.size.width(), self.size.height(), pixels)
            .internal_context("making an image of the pixels read back from the GPU")
    }
}

/// The pixels of `size` in `bytes`, whose rows are padded for the copy.
fn rows_without_padding(bytes: &[u8], size: ImageSize) -> Result<Vec<u8>> {
    let (unpadded_bytes_per_row, padded_bytes_per_row) = readback_bytes_per_row(size);
    let mut pixels = Vec::with_capacity(size.pixels_count() as usize * 4);
    for row in bytes.chunks_exact(padded_bytes_per_row as usize) {
        pixels.extend_from_slice(
            row.get(..unpadded_bytes_per_row as usize)
                .internal_context("a padded row is shorter than the pixels it holds")?,
        );
    }
    Ok(pixels)
}

/// Records a copy of `texture` as RGBA8 into a buffer the CPU can map, and
/// submits the frame: the one explicit mid-pull submit, since the CPU can
/// only map what was submitted.
fn submit_gpu_readback(
    ctx: &mut FrameContext<'_>,
    texture: &PooledTexture,
) -> Result<ReadbackMapping> {
    let size = texture.spec().size;
    ctx.frame.count(Counter::Readbacks);

    // Copy to our texture to make sure it's in the right format
    let staging_texture = ctx.acquire_texture(&TextureSpec {
        size,
        format: wgpu::TextureFormat::Rgba8Unorm, // Rgba8Unorm round-trips 8-bit values perfectly and is compatible with the TextureBlitter (which outputs vec4<f32>). Rgba8Uint would require a separate blit shader for no precision benefit.
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        mip_level_count: 1,
    })?;

    ctx.blit(
        texture.whole_view(),
        &staging_texture,
        BlitSettings::exact_copy(size),
    )?;

    // Copy to the buffer to get the pixels on the CPU
    let (_, padded_bytes_per_row) = readback_bytes_per_row(size);
    let size_in_bytes = u64::from(padded_bytes_per_row) * u64::from(size.height());
    let buffer = acquire_readback_buffer(ctx, size_in_bytes)?;

    ctx.frame.encoder().copy_texture_to_buffer(
        staging_texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bytes_per_row),
                rows_per_image: Some(size.height()),
            },
        },
        staging_texture.size(),
    );

    ctx.frame.flush()?;

    Ok(ReadbackMapping::new(
        buffer,
        ctx.gpu.device.clone(),
        size_in_bytes,
    ))
}

/// What a row of a readback's RGBA8 pixels of `size` takes, then what it
/// takes in the buffer, aligned for the copy.
fn readback_bytes_per_row(size: ImageSize) -> (u32, u32) {
    let unpadded = size.width() * 4;
    (unpadded, padded_bytes_per_row(unpadded))
}
