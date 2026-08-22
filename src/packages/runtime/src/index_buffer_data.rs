/// An index buffer plus everything a draw needs to know about it, so a render
/// pass never has to be told the count or the index width separately.
/// See `163-Self-Describing Geometry Buffers.md`.
#[derive(Debug, Clone)]
pub struct IndexBufferData {
    pub buffer: wgpu::Buffer,
    pub index_count: u32,
    pub format: wgpu::IndexFormat,
}
