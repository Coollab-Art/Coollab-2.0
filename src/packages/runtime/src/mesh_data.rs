/// Basic mesh data struct (subject to change)
#[derive(Clone)]
pub struct MeshData {
    pub vertex_buffer: Option<wgpu::Buffer>, // Optional because sometimes a vertex shader can generate its vertices based on num_elements only
    pub index_buffer: Option<wgpu::Buffer>,
    pub num_elements: u64, // Number of indices (or vertices if no index buffer)
}

impl std::fmt::Debug for MeshData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut debug = f.debug_struct("MeshData");
        debug.field("vertex_buffer", &self.vertex_buffer);
        debug.field("index_buffer", &self.index_buffer);
        debug.field("num_elements", &self.num_elements);
        debug.finish()
    }
}
