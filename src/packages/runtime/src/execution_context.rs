use crate::audio_capture::AudioCapture;
use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::TexturePool;
use crate::internal_variables::InternalVariables;
use crate::prelude::*;
use variables::prelude::VariableStore;

/// Shared resources that don't belong to any specific graph.
pub struct SharedContext<'a> {
    pub wgpu: &'a WgpuContext,
    pub variables: &'a dyn VariableStore,
    pub internal_variables: &'a InternalVariables,
    pub render_size: ImageSize,
    pub encoder: &'a mut Option<wgpu::CommandEncoder>,
    pub texture_pool: &'a mut TexturePool,
    pub image_library: &'a mut ImageLibrary,
    pub mipmap_generator: &'a mut MipmapGenerator,
    pub audio_capture: Option<&'a AudioCapture>,
}

impl<'a> SharedContext<'a> {
    /// Reborrow all fields with a shorter lifetime.
    /// Use this instead of manually listing all fields when passing to a subgraph.
    pub fn reborrow(&mut self) -> SharedContext<'_> {
        SharedContext {
            wgpu: self.wgpu,
            variables: self.variables,
            internal_variables: self.internal_variables,
            render_size: self.render_size,
            encoder: self.encoder,
            texture_pool: self.texture_pool,
            image_library: self.image_library,
            mipmap_generator: self.mipmap_generator,
            audio_capture: self.audio_capture,
        }
    }
}

/// Context passed to each node during execution.
/// Contains everything a node needs to produce its output.
pub struct ExecutionContext<'a> {
    pub wgpu: &'a WgpuContext,
    pub variables: &'a dyn VariableStore,
    pub internal_variables: &'a InternalVariables,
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
    pub node_outputs: &'a mut Vec<Option<NodeOutput>>,
    pub audio_capture: Option<&'a AudioCapture>,
}

impl<'a> ExecutionContext<'a> {
    pub fn new(
        shared: SharedContext<'a>,
        node_outputs: &'a mut Vec<Option<NodeOutput>>,
        resource_store: &'a mut ResourceStore,
    ) -> Self {
        Self {
            wgpu: shared.wgpu,
            variables: shared.variables,
            internal_variables: shared.internal_variables,
            render_size: shared.render_size,
            encoder: shared.encoder,
            texture_pool: shared.texture_pool,
            image_library: shared.image_library,
            mipmap_generator: shared.mipmap_generator,
            node_outputs,
            resource_store,
            audio_capture: shared.audio_capture,
        }
    }

    /// Generate mipmaps for the given texture. Convenience method that handles
    /// the split borrow between encoder and mipmap_generator.
    pub fn generate_mipmaps(&mut self, texture: &wgpu::Texture) -> Result<()> {
        let device = &self.wgpu.device;
        let encoder = self
            .encoder
            .as_mut()
            .ok_or("generate_mipmaps called without an encoder")?;
        self.mipmap_generator.generate(device, encoder, texture);
        Ok(())
    }

    /// Reborrow the shared resources
    pub fn shared_context(&mut self) -> SharedContext<'_> {
        SharedContext {
            wgpu: self.wgpu,
            variables: self.variables,
            internal_variables: self.internal_variables,
            render_size: self.render_size,
            encoder: self.encoder,
            texture_pool: self.texture_pool,
            image_library: self.image_library,
            mipmap_generator: self.mipmap_generator,
            audio_capture: self.audio_capture,
        }
    }
}
