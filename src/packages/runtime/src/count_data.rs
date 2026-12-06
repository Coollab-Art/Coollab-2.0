//! How many of something there are - a Table's rows, a pass's invocations,
//! a draw's instances - known on the CPU, or only on the GPU: a pool's alive
//! count is written there by the pass that appends its particles, and every
//! reader on the GPU (an indirect dispatch, an indirect draw, a shader
//! bounding its invocations) takes it as it is, with no readback.

use crate::buffer_data::storage_buffer_spec;
use crate::counters::Counter;
use crate::gpu::readback::{PendingReadback, ReadbackMapping, acquire_readback_buffer};
use crate::prelude::*;
use slots::prelude::{IntegerValue, Value};

/// A count, known on the CPU or only on the GPU. Cheap to clone.
#[derive(Clone, Debug)]
pub enum CountData {
    Known(u32),
    OnGpu(GpuCount),
}

/// A count only the GPU knows: one `u32` at the start of a buffer, which a
/// shader declares as `var<storage> count: u32` - or `atomic<u32>`, to
/// append through it - and the most it counts. Cheap to clone.
#[derive(Clone, Debug)]
pub struct GpuCount {
    buffer: PooledBuffer,
    /// The capacity of the buffers it counts, what a reader on the GPU
    /// clamps it to: an atomic appending past it counts elements no storage
    /// holds. `u32::MAX` while it counts no buffer, which bounds nothing.
    capacity: u32,
}

/// What a count's buffer holds.
pub(crate) const COUNT_SIZE_IN_BYTES: u64 = size_of::<u32>() as u64;

impl GpuCount {
    /// The count at the start of `buffer`, counting no buffer yet.
    pub(crate) fn new(buffer: PooledBuffer) -> Result<Self> {
        if buffer.size() < COUNT_SIZE_IN_BYTES {
            return Err(internal_error!(
                "a count lives in a buffer of {} bytes, too small for a u32",
                buffer.size()
            ));
        }
        Ok(Self {
            buffer,
            capacity: u32::MAX,
        })
    }

    pub(crate) fn buffer(&self) -> &PooledBuffer {
        &self.buffer
    }

    /// The most it counts: `u32::MAX` when it counts no buffer.
    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    /// Itself, counting the elements of a buffer of `capacity` elements too:
    /// at most the least of its capacity and that one.
    pub(crate) fn counting(self, capacity: usize) -> Self {
        let capacity = u32::try_from(capacity).unwrap_or(u32::MAX);
        Self {
            capacity: self.capacity.min(capacity),
            ..self
        }
    }

    /// Itself, counting no buffer any more: a pass appending through it
    /// without filling one.
    pub(crate) fn unbounded(self) -> Self {
        Self {
            capacity: u32::MAX,
            ..self
        }
    }

    /// As `PooledBuffer::bytes_held_alone`.
    pub(crate) fn bytes_held_alone(&self) -> u64 {
        self.buffer.bytes_held_alone()
    }
}

impl CountData {
    /// The count, when the CPU knows it.
    pub fn known(&self) -> Option<u32> {
        match self {
            CountData::Known(count) => Some(*count),
            CountData::OnGpu(_) => None,
        }
    }

    /// A count of `count` elements, a user error past what a `u32` holds:
    /// what a pass dispatches or draws.
    #[expect(
        clippy::map_err_ignore,
        reason = "a TryFromIntError says only that the number did not fit, which ours says with it"
    )]
    pub fn of_len(count: usize) -> Result<Self> {
        u32::try_from(count).map(CountData::Known).map_err(|_| {
            user_error!(
                "{count} is too many to count on the GPU, which counts up to {}",
                u32::MAX
            )
            .fix("use fewer elements")
        })
    }

    /// The buffer a pass binds it from, holding it as a `u32`: uploaded when
    /// it is known.
    pub(crate) fn to_gpu_buffer(&self, ctx: &mut FrameContext<'_>) -> Result<PooledBuffer> {
        match self {
            CountData::Known(count) => upload_count(*count, ctx),
            CountData::OnGpu(count) => Ok(count.buffer.clone()),
        }
    }

    /// The count a pass writes - an atomic it appends through: itself when
    /// it is on the GPU and held alone, otherwise a copy of it, a known one
    /// uploaded (`225-Ownership and In-Place Writes.md`).
    pub(crate) fn into_writable(self, ctx: &mut FrameContext<'_>) -> Result<GpuCount> {
        let GpuCount { buffer, capacity } = match self {
            CountData::OnGpu(count) => count,
            CountData::Known(count) => return GpuCount::new(upload_count(count, ctx)?),
        };
        let written = ctx.reuse_or(Taken::handed_over(buffer), |shared, ctx| {
            let copy = ctx
                .store
                .acquire_buffer(ctx.gpu, &storage_buffer_spec(COUNT_SIZE_IN_BYTES))?;
            ctx.frame.count(Counter::BufferCopies);
            ctx.frame
                .encoder()
                .copy_buffer_to_buffer(&shared, 0, &copy, 0, COUNT_SIZE_IN_BYTES);
            Ok(copy)
        })?;
        Ok(GpuCount {
            buffer: written,
            capacity,
        })
    }

    /// The count on the CPU, clamped to its capacity: at once when it is
    /// known, otherwise its copy into a readback recorded into the frame,
    /// which reaches the GPU with the frame's next submit. Read once: never
    /// kept in the store, since what reads a count back keeps it.
    pub(crate) fn record_readback(
        &self,
        ctx: &mut FrameContext<'_>,
    ) -> Result<PendingReadback<u32>> {
        let count = match self {
            CountData::Known(count) => return Ok(PendingReadback::ready(*count)),
            CountData::OnGpu(count) => count,
        };
        ctx.frame.count(Counter::Readbacks);
        let readback = acquire_readback_buffer(ctx, COUNT_SIZE_IN_BYTES)?;
        ctx.frame.encoder().copy_buffer_to_buffer(
            &count.buffer,
            0,
            &readback,
            0,
            COUNT_SIZE_IN_BYTES,
        );
        let capacity = count.capacity;
        Ok(PendingReadback::in_flight(
            ReadbackMapping::new(readback, ctx.gpu.device.clone(), COUNT_SIZE_IN_BYTES),
            move |bytes| Ok(count_from_bytes(bytes)?.min(capacity)),
            None,
        ))
    }
}

/// `count` as an `Integer`: what a count read back is.
pub(crate) fn integer_of_count(count: u32) -> Data {
    Data::Value(Value::Integer(IntegerValue(i64::from(count))))
}

/// `count` in a buffer a pass binds for storage and copies.
fn upload_count(count: u32, ctx: &mut FrameContext<'_>) -> Result<PooledBuffer> {
    ctx.upload_buffer(
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        &count.to_le_bytes(),
    )
}

/// The count in the first bytes of a readback.
pub(crate) fn count_from_bytes(bytes: &[u8]) -> Result<u32> {
    let bytes: [u8; 4] = bytes
        .get(..4)
        .and_then(|bytes| bytes.try_into().ok())
        .internal_context("a count read back in fewer than 4 bytes")?;
    Ok(u32::from_le_bytes(bytes))
}
