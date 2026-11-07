use crate::gpu::cache_store::OpenFrame;
use crate::gpu::wgpu_context::GpuDevice;
use crate::prelude::*;
use wgpu::util::StagingBelt;

/// What one chunk of the staging belt holds; an upload above it goes through
/// a buffer of its own, so the belt never keeps a 4K float image's worth of
/// memory alive for the next frame.
pub const STAGING_CHUNK_SIZE: wgpu::BufferAddress = 1 << 20;

/// One submit's worth of GPU work: a pull's, mostly, and also the work an
/// app does between pulls (an upload, a readback - `Runtime::with_frame`)
/// and an instantiation's warm-up. The command encoder is opened by whoever
/// first records, and uploads go in as copies from staging memory, so a
/// texture uploaded after a command that reads what it replaces lands after
/// it. `flush` submits the lot through `GpuDevice::submit`; a readback
/// flushes early, the one explicit mid-pull submit. What the frame
/// publishes or releases reaches other threads only once it is submitted.
/// See `218-Keys and Pull Execution.md` and `219-Cache Store.md`.
pub struct FrameEncoder {
    gpu: GpuDevice,
    belt: StagingBelt,
    encoder: Option<wgpu::CommandEncoder>,
    store: CacheStore,
    to_publish: Vec<Arc<KeyedOutputs>>,
    /// Outputs this frame may read again, not worth publishing.
    held_for_the_frame: Vec<Arc<KeyedOutputs>>,
    open_frame: OpenFrame,
}

impl FrameEncoder {
    pub fn new(gpu: GpuDevice, belt: StagingBelt, store: CacheStore) -> Self {
        Self {
            gpu,
            belt,
            encoder: None,
            store,
            to_publish: Vec::new(),
            held_for_the_frame: Vec::new(),
            open_frame: OpenFrame::begin(),
        }
    }

    /// Publishes `outputs` in the store once the commands that wrote them
    /// are submitted: a frame on another thread reading them before would
    /// run before they are written. Never, if the frame is not submitted.
    pub fn publish_on_submit(&mut self, outputs: Arc<KeyedOutputs>) {
        self.to_publish.push(outputs);
    }

    /// Keeps `outputs` for this frame to find again by key, without
    /// publishing them.
    pub fn hold_for_the_frame(&mut self, outputs: Arc<KeyedOutputs>) {
        self.held_for_the_frame.push(outputs);
    }

    /// What this frame holds under `key`, to publish or for itself: the
    /// store does not have it yet, and this frame may read it.
    pub fn held(&self, key: Key) -> Option<Arc<KeyedOutputs>> {
        self.to_publish
            .iter()
            .chain(&self.held_for_the_frame)
            .find(|outputs| outputs.key == key)
            .cloned()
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
        let expected_len = bytes_per_row as usize * size.height() as usize;
        if rows.len() != expected_len {
            return Err(internal_error!(
                "uploading {} bytes to a {}x{} texture of {bytes_per_row} bytes a row, which takes {expected_len}",
                rows.len(),
                size.width(),
                size.height()
            ));
        }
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

    /// Writes `bytes` at the start of `buffer` (at least as big, see
    /// `padded_buffer_size`), as a copy recorded in the encoder: padded with
    /// zeros to whole 4-byte words, since a copy moves whole words.
    pub fn write_buffer(&mut self, buffer: &wgpu::Buffer, bytes: &[u8]) -> Result<()> {
        let Some(size) = wgpu::BufferSize::new(
            (bytes.len() as wgpu::BufferAddress).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT),
        ) else {
            return Ok(()); // Nothing to write.
        };
        // `encoder()` would borrow all of `self`, and the belt is borrowed
        // alongside.
        let encoder = self.encoder.get_or_insert_with(|| {
            self.gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("frame"),
                })
        });
        let mut view = self.belt.write_buffer(encoder, buffer, 0, size);
        view.slice(..bytes.len()).copy_from_slice(bytes);
        view.slice(bytes.len()..)
            .copy_from_slice(&vec![0; size.get() as usize - bytes.len()]);
        Ok(())
    }

    /// Submits what was recorded, nothing when nothing was, and hands the
    /// staging memory back to the belt once the GPU is done with it. With no
    /// encoder nothing was allocated either: every upload records a copy.
    /// Then publishes and releases what was held for the submit.
    pub fn flush(&mut self) -> Result<()> {
        if let Some(encoder) = self.encoder.take() {
            self.belt.finish_and_recall_on_submit(&encoder);
            self.gpu.submit(encoder)?;
        }
        for outputs in std::mem::take(&mut self.to_publish) {
            self.store.publish(outputs);
        }
        self.held_for_the_frame.clear();
        self.open_frame.on_submitted();
        Ok(())
    }

    /// The belt, to keep for the next frame.
    pub fn into_belt(self) -> StagingBelt {
        self.belt
    }
}
