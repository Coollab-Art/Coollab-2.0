use crate::gpu::cache_store::PooledBuffer;
/// An index buffer plus everything a draw needs to know about it, so a render
/// pass never has to be told the count or the index width separately.
/// See `163-Self-Describing Geometry Buffers.md`.
#[derive(Debug, Clone)]
pub struct IndexBufferData {
    pub buffer: PooledBuffer,
    pub index_count: u32,
    pub format: wgpu::IndexFormat,
}
