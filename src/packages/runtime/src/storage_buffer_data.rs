use crate::counters::Counter;
use crate::prelude::*;

/// A buffer a compute shader binds as `var<storage>`. The pooled buffer may be
/// larger than `size_in_bytes` (`padded_buffer_size`); a pass binds only that
/// range, so `arrayLength` counts what the producer asked for.
#[derive(Debug, Clone)]
pub struct StorageBufferData {
    pub buffer: PooledBuffer,
    pub size_in_bytes: u64,
}

impl StorageBufferData {
    /// The buffer an op writes: itself when the op holds it alone, a copy
    /// otherwise. WGSL has no write-only storage buffer, so a write always
    /// reads the content first. The op must own the buffer
    /// (`GpuContext::take`). See `225-Ownership and In-Place Writes.md`.
    pub fn into_writable(self, ctx: &mut FrameContext<'_>) -> Result<StorageBufferData> {
        if self.buffer.is_uniquely_held() {
            ctx.frame.count(Counter::InPlaceWrites);
            return Ok(self);
        }
        if !self.buffer.usage().contains(wgpu::BufferUsages::COPY_SRC) {
            return Err(internal_error!(
                "a storage buffer is shared but cannot be copied: it lacks COPY_SRC"
            ));
        }
        let copy = ctx
            .store
            .acquire_buffer(ctx.gpu, &storage_buffer_spec(self.size_in_bytes))?;
        ctx.frame.count(Counter::BufferCopies);
        ctx.frame
            .encoder()
            .copy_buffer_to_buffer(&self.buffer, 0, &copy, 0, self.size_in_bytes);
        Ok(StorageBufferData {
            buffer: copy,
            size_in_bytes: self.size_in_bytes,
        })
    }
}

/// The buffer a storage buffer of `size_in_bytes` lives in: bound for storage,
/// cleared, and copied from and into.
pub(crate) fn storage_buffer_spec(size_in_bytes: u64) -> BufferSpec {
    BufferSpec {
        size: padded_buffer_size(size_in_bytes as usize),
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_SRC
            | wgpu::BufferUsages::COPY_DST,
    }
}
