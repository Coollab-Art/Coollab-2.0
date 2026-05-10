use crate::gpu::texture_pool::{max_mip_levels, PooledTexture, TexturePool, TextureSpec};
use crate::prelude::*;

/// Two textures that alternate between read and write roles across frames.
/// Used for persistent ISF buffers (e.g. Game of Life, motion blur).
/// Textures are lazily allocated on first use and reallocated when render_size changes.
#[derive(Debug)]
pub struct PingPongTexture {
    textures: [Option<PooledTexture>; 2],
    current_read_index: usize,
    format: wgpu::TextureFormat,
    current_size: Option<ImageSize>,
    version: u64,
}

impl PingPongTexture {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        Self {
            textures: [None, None],
            current_read_index: 0,
            format,
            current_size: None,
            version: 0,
        }
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// Returns the current read side of the ping-pong (last frame's written texture).
    /// Returns None if not yet allocated (first frame, before any write).
    pub fn read_texture(&self) -> Option<&PooledTexture> {
        self.textures[self.current_read_index].as_ref()
    }

    // TODO(GPU) can probably be removed
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// Returns the write side of the ping-pong, then swaps the read/write indices and bumps the version.
    /// Lazily allocates both textures on first call. Reallocates if pass_size changed.
    ///
    /// **IMPORTANT - ordering pitfall**: Bind groups that use `read_texture()` MUST be created
    /// BEFORE calling this method. After the swap, `read_texture()` returns the yet-to-be-written
    /// texture instead of last frame's data. Cf how `RtnFullscreenShader::render()` handles this
    pub fn acquire_for_write_and_swap_textures(
        &mut self,
        device: &wgpu::Device,
        texture_pool: &mut TexturePool,
        pass_size: ImageSize,
    ) -> PooledTexture {
        self.ensure_allocated(device, texture_pool, pass_size);
        let write_index = 1 - self.current_read_index;
        let texture = self.textures[write_index]
            .clone()
            .expect("PingPongTexture should be allocated after ensure_allocated()");
        // Swap: the texture we just wrote to becomes the read side for next time
        self.current_read_index = write_index;
        self.version += 1;
        texture
    }

    fn ensure_allocated(
        &mut self,
        device: &wgpu::Device,
        texture_pool: &mut TexturePool,
        render_size: ImageSize,
    ) {
        if self.current_size == Some(render_size)
            && self.textures[0].is_some()
            && self.textures[1].is_some()
        {
            return;
        }

        let spec = TextureSpec {
            size: render_size,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            mip_level_count: max_mip_levels(render_size),
        };
        self.textures[0] = Some(texture_pool.acquire(device, &spec));
        self.textures[1] = Some(texture_pool.acquire(device, &spec));
        self.current_size = Some(render_size);
    }
}
