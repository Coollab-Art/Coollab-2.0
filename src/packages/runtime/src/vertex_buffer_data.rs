/// Vertex buffer with its layout and vertex count
#[derive(Clone)]
pub struct VertexBufferData {
    pub buffer: wgpu::Buffer,
    pub layout: wgpu::VertexBufferLayout<'static>,
    pub vertex_count: u32,
}

impl std::fmt::Debug for VertexBufferData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut debug = f.debug_struct("VertexBufferData");
        debug.field("buffer", &self.buffer);
        debug.field("vertex_count", &self.vertex_count);
        debug.finish()
    }
}
