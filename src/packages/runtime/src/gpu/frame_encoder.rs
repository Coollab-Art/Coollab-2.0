use crate::counters::Counter;
use crate::gpu::cache_store::OpenFrame;
use crate::gpu::wgpu_context::GpuDevice;
use crate::op_profiler::{FrameTimer, OpCallId, PassTimestamps};
use crate::operations::prelude::OperationKind;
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
    to_publish: Vec<(Arc<KeyedOutputs>, Retention)>,
    /// Outputs this frame may read again, not worth publishing.
    held_for_the_frame: Vec<Arc<KeyedOutputs>>,
    open_frame: OpenFrame,
    /// What times the passes of a profiled pull (`OpProfiler`).
    timer: Option<FrameTimer>,
    /// The op running: what a pass opened now is timed for, and what a copy
    /// is counted for.
    running_op: Option<RunningOp>,
}

/// An op running in a frame.
#[derive(Debug, Clone)]
pub(crate) struct RunningOp {
    pub kind: OperationKind,
    /// Only while the pull is timed: what its passes are timed for.
    pub id: Option<OpCallId>,
}

impl FrameEncoder {
    /// A frame encoder with a staging belt of its own, dropped with it.
    pub fn with_new_belt(gpu: GpuDevice, store: CacheStore) -> Self {
        let belt = new_staging_belt(&gpu);
        Self::new(gpu, belt, store)
    }

    pub fn new(gpu: GpuDevice, belt: StagingBelt, store: CacheStore) -> Self {
        Self {
            gpu,
            belt,
            encoder: None,
            store,
            to_publish: Vec::new(),
            held_for_the_frame: Vec::new(),
            open_frame: OpenFrame::begin(),
            timer: None,
            running_op: None,
        }
    }

    /// `op` runs from now, until [`Self::leave_op`] with what this returns:
    /// a function it calls enters its own ops in between.
    pub(crate) fn enter_op(&mut self, op: RunningOp) -> Option<RunningOp> {
        self.running_op.replace(op)
    }

    pub(crate) fn leave_op(&mut self, before: Option<RunningOp>) {
        self.running_op = before;
    }

    /// Counts one more `counter`, for the op running.
    pub(crate) fn count(&self, counter: Counter) {
        self.store
            .counters()
            .increment_for_op(counter, self.running_op.as_ref().map(|op| op.kind));
    }

    pub(crate) fn start_timing(&mut self, timer: Option<FrameTimer>) {
        self.timer = timer;
    }

    /// Ends the timing, recording the copy of the timestamps to where they
    /// are read back from: after every pass of the frame.
    pub(crate) fn finish_timing(&mut self) -> Option<FrameTimer> {
        let timer = self.timer.take()?;
        if timer.opened_any_pass() {
            timer.resolve(self.encoder());
        }
        Some(timer)
    }

    /// A render pass in the frame's encoder, timed for the op running when
    /// the pull is profiled.
    pub fn begin_render_pass(
        &mut self,
        label: Option<&str>,
        color_attachments: &[Option<wgpu::RenderPassColorAttachment<'_>>],
        depth_stencil_attachment: Option<wgpu::RenderPassDepthStencilAttachment<'_>>,
    ) -> wgpu::RenderPass<'_> {
        let timestamps = self.pass_timestamps();
        #[expect(
            clippy::disallowed_methods,
            reason = "the one place a pass begins, with its timestamps"
        )]
        self.encoder()
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label,
                color_attachments,
                depth_stencil_attachment,
                timestamp_writes: timestamps.as_ref().map(PassTimestamps::render),
                occlusion_query_set: None,
                multiview_mask: None,
            })
    }

    /// A compute pass in the frame's encoder, timed for the op running when
    /// the pull is profiled.
    pub fn begin_compute_pass(&mut self, label: Option<&str>) -> wgpu::ComputePass<'_> {
        let timestamps = self.pass_timestamps();
        #[expect(
            clippy::disallowed_methods,
            reason = "the one place a pass begins, with its timestamps"
        )]
        self.encoder()
            .begin_compute_pass(&wgpu::ComputePassDescriptor {
                label,
                timestamp_writes: timestamps.as_ref().map(PassTimestamps::compute),
            })
    }

    pub(crate) fn is_timing(&self) -> bool {
        self.timer.is_some()
    }

    /// The timestamps the next pass writes: `None` when the pull is not
    /// timed.
    fn pass_timestamps(&mut self) -> Option<PassTimestamps> {
        let op = self.running_op.as_ref().and_then(|op| op.id.clone());
        self.timer
            .as_mut()?
            .next_pass_timestamps(&self.gpu, &self.store, op)
    }

    /// Publishes `outputs` in the store once the commands that wrote them
    /// are submitted: a frame on another thread reading them before would
    /// run before they are written. Never, if the frame is not submitted.
    pub fn publish_on_submit(&mut self, outputs: Arc<KeyedOutputs>, retention: Retention) {
        self.to_publish.push((outputs, retention));
    }

    /// Keeps `outputs` for this frame to find again by key, without
    /// publishing them.
    pub fn hold_for_the_frame(&mut self, outputs: Arc<KeyedOutputs>) {
        self.held_for_the_frame.push(outputs);
    }

    /// What this frame holds under `key`, to publish or for itself: the
    /// store does not have it yet, and this frame may read it.
    pub fn find_held(&self, key: Key) -> Option<Arc<KeyedOutputs>> {
        self.to_publish
            .iter()
            .map(|(outputs, _)| outputs)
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
        self.count_upload(rows.len());
        let padded_bytes_per_row = padded_bytes_per_row(bytes_per_row);
        let expected_len = bytes_per_row as usize * size.height() as usize;
        if rows.len() != expected_len {
            return Err(internal_error!(
                "uploading {} bytes to a {}x{} texture of {bytes_per_row} bytes a row, which takes {expected_len}",
                rows.len(),
                size.width(),
                size.height()
            ));
        }
        let staging_len = wgpu::BufferSize::new(padded_bytes_per_row as u64 * size.height() as u64)
            .internal_context("uploading an empty image to a texture")?;
        // A row-aligned allocation keeps the copy's offset aligned too.
        let (buffer, offset) = self.staging(
            staging_len,
            wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64,
            |view| {
                for (row_index, row) in rows.chunks_exact(bytes_per_row as usize).enumerate() {
                    let start = row_index * padded_bytes_per_row as usize;
                    view.slice(start..start + bytes_per_row as usize)
                        .copy_from_slice(row);
                }
            },
        )?;
        self.encoder().copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(size.height()),
                },
            },
            texture.as_image_copy(),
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
        self.count_upload(bytes.len());
        let Some(size) = wgpu::BufferSize::new(
            (bytes.len() as wgpu::BufferAddress).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT),
        ) else {
            return Ok(()); // Nothing to write.
        };
        let (staging, offset) = self.staging(size, wgpu::COPY_BUFFER_ALIGNMENT, |view| {
            view.slice(..bytes.len()).copy_from_slice(bytes);
            view.slice(bytes.len()..).fill(0);
        })?;
        self.encoder()
            .copy_buffer_to_buffer(&staging, offset, buffer, 0, size.get());
        Ok(())
    }

    /// `len` bytes of staging memory, filled by `fill`, to copy from at the
    /// returned offset: a slice of the belt, or a buffer of its own above
    /// `STAGING_CHUNK_SIZE`.
    fn staging(
        &mut self,
        len: wgpu::BufferSize,
        alignment: wgpu::BufferAddress,
        fill: impl FnOnce(&mut wgpu::BufferViewMut),
    ) -> Result<(wgpu::Buffer, wgpu::BufferAddress)> {
        if len.get() <= STAGING_CHUNK_SIZE {
            let alignment =
                wgpu::BufferSize::new(alignment).internal_context("the copy alignment is zero")?;
            let slice = self.belt.allocate(len, alignment);
            fill(&mut slice.get_mapped_range_mut()?);
            return Ok((slice.buffer().clone(), slice.offset()));
        }
        let buffer = self.store.create_transient_buffer(
            &self.gpu,
            &wgpu::BufferDescriptor {
                label: Some("large upload"),
                size: len.get(),
                usage: wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            },
        )?;
        fill(&mut buffer.slice(..).get_mapped_range_mut()?);
        buffer.unmap();
        Ok((buffer, 0))
    }

    fn count_upload(&self, bytes: usize) {
        self.count(Counter::Uploads);
        self.store
            .counters()
            .add(Counter::UploadedBytes, bytes as u64);
    }

    /// Submits what was recorded, nothing when nothing was, and hands the
    /// staging memory back to the belt once the GPU is done with it. Then
    /// publishes what was held for the submit, once it succeeded: a failed
    /// submit ran none of the commands that wrote it.
    pub fn flush(&mut self) -> Result<()> {
        let to_publish = std::mem::take(&mut self.to_publish);
        self.held_for_the_frame.clear();
        // With no encoder nothing was allocated either: every upload
        // records a copy.
        let submitted = match self.encoder.take() {
            Some(encoder) => {
                self.belt.finish_and_recall_on_submit(&encoder);
                self.store.counters().add(Counter::Submits, 1);
                self.gpu.submit(encoder)
            }
            None => Ok(()),
        };
        if submitted.is_ok() {
            for (outputs, retention) in to_publish {
                self.store.publish(outputs, retention);
            }
        }
        // Free either way: unsubmitted commands never run.
        self.open_frame.hand_over_releases();
        submitted
    }

    /// The belt, to keep for the next frame.
    pub fn into_belt(self) -> StagingBelt {
        self.belt
    }

    /// Flushes what `result`'s work recorded, even when it failed: what it
    /// recorded is submitted. The work's error comes first.
    pub fn flush_after<T>(&mut self, result: Result<T>) -> Result<T> {
        let flushed = self.flush();
        let value = result?;
        flushed?;
        Ok(value)
    }
}

/// A staging belt of `STAGING_CHUNK_SIZE` chunks.
pub fn new_staging_belt(gpu: &GpuDevice) -> StagingBelt {
    StagingBelt::new(gpu.device.clone(), STAGING_CHUNK_SIZE)
}

/// What a copy between a texture and a buffer takes for a row of
/// `bytes_per_row` bytes: rows start on `COPY_BYTES_PER_ROW_ALIGNMENT`.
pub(crate) fn padded_bytes_per_row(bytes_per_row: u32) -> u32 {
    bytes_per_row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use slots::prelude::ColorValue;

    /// What a frame would publish is written by its commands: when the
    /// submit fails they never ran, and nothing is published, not even by
    /// the next flush.
    #[test]
    fn a_failed_submit_publishes_nothing() {
        let runtime = Runtime::new_headless().unwrap();
        let gpu = runtime.gpu();
        let store = CacheStore::default();
        let mut frame = FrameEncoder::with_new_belt(gpu.clone(), store.clone());
        let key = Key::of(&1u8);
        frame.publish_on_submit(
            Arc::new(KeyedOutputs::single(
                key,
                Data::Image(ImageData::flat_color(
                    key,
                    ColorValue::new(1., 0., 0., 1.),
                    ImageSize::ONE_PIXEL,
                    ImageSpan::default(),
                )),
            )),
            Retention::UntilIdle,
        );
        // A copy out of a buffer that allows none: refused at submit.
        let spec = BufferSpec {
            size: 4,
            usage: wgpu::BufferUsages::UNIFORM,
        };
        let source = store.acquire_buffer(gpu, &spec).unwrap();
        let destination = store.acquire_buffer(gpu, &spec).unwrap();
        frame
            .encoder()
            .copy_buffer_to_buffer(&source, 0, &destination, 0, 4);
        assert!(frame.flush().is_err());
        frame.flush().unwrap();
        assert!(store.get(key).is_none());
    }
}
