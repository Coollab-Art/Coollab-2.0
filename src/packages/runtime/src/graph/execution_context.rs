use crate::audio::AudioCapture;
use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::TexturePool;
use crate::prelude::*;
use variables::prelude::VariableStore;

/// GPU resources for texture-oriented `ImageData` operations (upload, resize, readback).
/// Construct via `Runtime::texture_context` or `ExecutionContext::texture_context`.
pub struct TextureContext<'a> {
    pub wgpu: &'a WgpuContext,
    pub texture_pool: &'a mut TexturePool,
    pub mipmap_generator: &'a mut MipmapGenerator,
    pub blitter_cache: &'a mut BlitterCache,
}

/// Shared resources that don't belong to any specific graph.
pub struct SharedContext<'a> {
    pub wgpu: &'a WgpuContext,
    pub variables: &'a dyn VariableStore,
    pub render_size: ImageSize,
    pub encoder: &'a mut Option<wgpu::CommandEncoder>,
    pub texture_pool: &'a mut TexturePool,
    pub image_library: &'a mut ImageLibrary,
    pub mipmap_generator: &'a mut MipmapGenerator,
    pub sampler_cache: &'a mut SamplerCache,
    pub blitter_cache: &'a mut BlitterCache,
    pub audio_capture: Option<&'a AudioCapture>,
}

impl<'a> SharedContext<'a> {
    /// Reborrow all fields with a shorter lifetime.
    /// Use this instead of manually listing all fields when passing to a subgraph.
    pub fn reborrow(&mut self) -> SharedContext<'_> {
        SharedContext {
            wgpu: self.wgpu,
            variables: self.variables,
            render_size: self.render_size,
            encoder: self.encoder,
            texture_pool: self.texture_pool,
            image_library: self.image_library,
            mipmap_generator: self.mipmap_generator,
            sampler_cache: self.sampler_cache,
            blitter_cache: self.blitter_cache,
            audio_capture: self.audio_capture,
        }
    }
}

/// Context passed to each node's `execute`. Inputs arrive via the separate
/// `inputs` parameter, not through this struct — see `84-Pure Node Inputs.md`.
pub struct ExecutionContext<'a> {
    pub wgpu: &'a WgpuContext,
    pub variables: &'a dyn VariableStore,
    pub render_size: ImageSize,
    /// Shared command encoder for GPU nodes. Created lazily when a GPU node
    /// needs it, flushed when a CPU node needs GPU results or at end of frame.
    pub encoder: &'a mut Option<wgpu::CommandEncoder>,
    /// Nodes must acquire textures from here, never `device.create_texture()`.
    pub texture_pool: &'a mut TexturePool,
    pub image_library: &'a mut ImageLibrary,
    pub resource_store: &'a mut ResourceStore,
    pub mipmap_generator: &'a mut MipmapGenerator,
    pub sampler_cache: &'a mut SamplerCache,
    pub blitter_cache: &'a mut BlitterCache,
    pub audio_capture: Option<&'a AudioCapture>,
}

impl<'a> ExecutionContext<'a> {
    pub fn new(shared: SharedContext<'a>, resource_store: &'a mut ResourceStore) -> Self {
        Self {
            wgpu: shared.wgpu,
            variables: shared.variables,
            render_size: shared.render_size,
            encoder: shared.encoder,
            texture_pool: shared.texture_pool,
            image_library: shared.image_library,
            mipmap_generator: shared.mipmap_generator,
            sampler_cache: shared.sampler_cache,
            blitter_cache: shared.blitter_cache,
            resource_store,
            audio_capture: shared.audio_capture,
        }
    }

    pub fn texture_context(&mut self) -> TextureContext<'_> {
        TextureContext {
            wgpu: self.wgpu,
            texture_pool: self.texture_pool,
            mipmap_generator: self.mipmap_generator,
            blitter_cache: self.blitter_cache,
        }
    }

    pub fn generate_mipmaps(&mut self, texture: &wgpu::Texture) -> Result<()> {
        let device = &self.wgpu.device;
        let encoder = self
            .encoder
            .as_mut()
            .ok_or("generate_mipmaps called without an encoder")?;
        self.mipmap_generator.generate(device, encoder, texture);
        Ok(())
    }

    pub fn shared_context(&mut self) -> SharedContext<'_> {
        SharedContext {
            wgpu: self.wgpu,
            variables: self.variables,
            render_size: self.render_size,
            encoder: self.encoder,
            texture_pool: self.texture_pool,
            image_library: self.image_library,
            mipmap_generator: self.mipmap_generator,
            sampler_cache: self.sampler_cache,
            blitter_cache: self.blitter_cache,
            audio_capture: self.audio_capture,
        }
    }
}
