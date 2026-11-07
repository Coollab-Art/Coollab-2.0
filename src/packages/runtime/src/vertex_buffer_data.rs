use crate::gpu::cache_store::PooledBuffer;
/// A vertex buffer and how many elements (vertices or instances) it holds, so a
/// render pass can resolve "draw everything the buffers hold" without knowing
/// the pipeline's stride. Whoever creates the buffer knows the count: for baked
/// data it is reflection-derived at graph-build time, and an op that generates
/// geometry per frame knows what it wrote. See `163-Self-Describing Geometry Buffers.md`.
#[derive(Debug, Clone)]
pub struct VertexBufferData {
    pub buffer: PooledBuffer,
    pub element_count: u32,
}
