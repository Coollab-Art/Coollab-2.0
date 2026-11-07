//! One pull's GPU work: the command encoder, opened by whoever first
//! records, and the uploads that must land in it in order, submitted once.

use crate::gpu::wgpu_context::GpuDevice;
use crate::prelude::*;
use wgpu::util::StagingBelt;

/// What one chunk of the staging belt holds; an upload above it goes through
/// a buffer of its own, so the belt never keeps a 4K float image's worth of
/// memory alive for the next frame.
pub const STAGING_CHUNK_SIZE: wgpu::BufferAddress = 1 << 20;

/// The encoder of one pull. Every GPU command of the pull is recorded here,
/// the uploads among them as copies from staging memory, so a texture
/// uploaded after a command that reads what it replaces lands after it.
/// `flush` submits the lot: the single flush point, where wgpu reports the
/// render-pass validation errors it defers to `finish()` (`150-Encoder
/// Submit Error Scope.md`). A readback flushes early, as the one explicit
/// mid-pull submit. See `218-Keys and Pull Execution.md`.
pub struct FrameEncoder {
    gpu: GpuDevice,
    belt: StagingBelt,
    encoder: Option<wgpu::CommandEncoder>,
}

impl FrameEncoder {
    pub fn new(gpu: GpuDevice, belt: StagingBelt) -> Self {
        Self {
            gpu,
            belt,
            encoder: None,
        }
    }

    /// The pull's encoder, opened on first use.
    pub fn encoder(&mut self) -> &mut wgpu::CommandEncoder {
        self.encoder.get_or_insert_with(|| {
            self.gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("frame"),
                })
        })
    }

    /// Uploads `rows` - `size.height()` rows of `bytes_per_row` bytes, tightly
    /// packed - into mip 0 of `texture`, as a copy recorded in the encoder.
    pub fn write_texture(
        &mut self,
        texture: &wgpu::Texture,
        rows: &[u8],
        bytes_per_row: u32,
        size: ImageSize,
    ) -> Result<()> {
        let padded_bytes_per_row = bytes_per_row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_len = padded_bytes_per_row as u64 * size.height() as u64;
        let staging_len = wgpu::BufferSize::new(padded_len)
            .internal_context("uploading an empty image to a texture")?;
        let copy_rows = |view: &mut wgpu::BufferViewMut| {
            for (row_index, row) in rows.chunks_exact(bytes_per_row as usize).enumerate() {
                let start = row_index * padded_bytes_per_row as usize;
                view.slice(start..start + bytes_per_row as usize)
                    .copy_from_slice(row);
            }
        };
        // A row-aligned allocation keeps the copy's offset aligned too.
        let alignment = wgpu::BufferSize::new(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64)
            .internal_context("the copy alignment is zero")?;
        let (buffer, offset) = if padded_len <= STAGING_CHUNK_SIZE {
            let slice = self.belt.allocate(staging_len, alignment);
            copy_rows(&mut slice.get_mapped_range_mut()?);
            (slice.buffer().clone(), slice.offset())
        } else {
            let buffer = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("texture upload"),
                size: padded_len,
                usage: wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            });
            copy_rows(&mut buffer.slice(..).get_mapped_range_mut()?);
            buffer.unmap();
            (buffer, 0)
        };
        self.encoder().copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(size.height()),
                },
            },
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: size.width(),
                height: size.height(),
                depth_or_array_layers: 1,
            },
        );
        Ok(())
    }

    /// Submits what was recorded, nothing when nothing was, and hands the
    /// staging memory back to the belt once the GPU is done with it.
    pub fn flush(&mut self) -> Result<()> {
        match self.encoder.take() {
            Some(encoder) => {
                self.belt.finish_and_recall_on_submit(&encoder);
                self.gpu.submit(encoder)
            }
            None => {
                // Nothing allocated either, since every upload records a copy.
                self.belt.finish();
                self.belt.recall();
                Ok(())
            }
        }
    }

    /// The belt, to keep for the next frame.
    pub fn into_belt(self) -> StagingBelt {
        self.belt
    }
}
