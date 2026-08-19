/// Index buffer with its index count
#[derive(Clone)]
pub struct IndexBufferData {
    pub buffer: wgpu::Buffer,
    pub index_count: u32,
}

impl std::fmt::Debug for IndexBufferData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut debug = f.debug_struct("IndexBufferData");
        debug.field("buffer", &self.buffer);
        debug.field("index_count", &self.index_count);
        debug.finish()
    }
}
