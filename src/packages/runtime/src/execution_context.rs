use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::TexturePool;
use crate::internal_variables::InternalVariables;
use crate::prelude::*;
use petgraph::graph::NodeIndex;
use variables::prelude::VariableStore;

/// Context passed to each node during execution.
/// Contains everything a node needs to produce its output.
pub struct ExecutionContext<'a> {
    pub wgpu: &'a WgpuContext,
    pub variables: &'a dyn VariableStore,
    pub internal_variables: &'a InternalVariables,
    pub node_outputs: &'a mut HashMap<NodeIndex, NodeOutput>,
    /// Maps RuntimeNodeId (used by descs) to petgraph NodeIndex (used by node_outputs).
    pub id_to_index: &'a HashMap<RuntimeNodeId, NodeIndex>,
    pub render_size: ImageSize,
    /// Shared command encoder for GPU nodes. Created lazily when a GPU node
    /// needs it, flushed when a CPU node needs GPU results or at end of frame.
    pub encoder: &'a mut Option<wgpu::CommandEncoder>,
    /// Pool of reusable GPU textures. Nodes acquire textures from the pool
    /// instead of creating them from scratch each frame.
    pub texture_pool: &'a mut TexturePool,
    pub image_library: &'a mut ImageLibrary,
    pub resource_store: &'a mut ResourceStore,
    pub mipmap_generator: &'a mut MipmapGenerator,
}

impl ExecutionContext<'_> {
    /// Generate mipmaps for the given texture. Convenience method that handles
    /// the split borrow between encoder and mipmap_generator.
    pub fn generate_mipmaps(&mut self, texture: &wgpu::Texture) -> Result<()> {
        let device = &self.wgpu.device;
        let encoder = self.encoder.as_mut().ok_or(
            "generate_mipmaps called without an encoder",
        )?;
        self.mipmap_generator.generate(device, encoder, texture);
        Ok(())
    }
}
