use crate::prelude::*;
use std::sync::Mutex;
use tracing::debug;
use wgpu::util::DeviceExt;

/// Number of mip levels needed to fully describe a texture of `size` (i.e.
/// `floor(log2(max(width, height))) + 1`). Returns 1 for zero-sized inputs.
pub fn max_mip_levels(size: ImageSize) -> u32 {
    let max_dim = size.width.max(size.height);
    if max_dim == 0 {
        return 1;
    }
    (max_dim as f32).log2().floor() as u32 + 1
}

/// Description of desired texture properties for pool matching.
///
/// **Mipmap contract**: Any texture with `mip_level_count > 1` MUST have its mipmaps regenerated
/// after every write. Currently this happens in 2 places:
/// - `RtnRenderPass::render()` (after rendering to a texture)
/// - `convert_cpu_image_to_gpu()` (after uploading CPU data)
///
/// See `24-Mipmap Generation and LOD Bias.md`.
// TODO(GPU) Consider a typestate pattern where `TexturePool::acquire()` returns a `DirtyTexture` that must be converted to `PooledTexture` via `generate_mipmaps()`, making it a compile-time error to forget mipmap generation.
pub struct TextureSpec {
    pub size: ImageSize,
    pub format: wgpu::TextureFormat,
    pub usage: wgpu::TextureUsages,
    pub mip_level_count: u32,
}

/// Reference-counted handle to a texture owned by the `TexturePool`. Cheap to
/// clone; `Arc::strong_count == 1` is the pool's signal that the texture is
/// available for reuse.
#[derive(Clone, Debug)]
pub struct PooledTexture(Arc<PooledTextureInner>);

#[derive(Debug)]
struct PooledTextureInner {
    texture: wgpu::Texture,
    /// Lazily-built UBO holding `vec2(width, height)` for shaders that need
    /// the texture's pixel size. Tied to the texture's lifetime since the
    /// values only change when the texture is reallocated (and a fresh
    /// `PooledTextureInner` is built then).
    size_uniform_buffer: Mutex<Option<wgpu::Buffer>>,
}

impl std::ops::Deref for PooledTexture {
    type Target = wgpu::Texture;
    fn deref(&self) -> &wgpu::Texture {
        &self.0.texture
    }
}

impl PooledTexture {
    /// Lazily build (and cache) a uniform buffer holding this texture's pixel size as
    /// `vec2(width_in_pixels, height_in_pixels)` (two `f32`s). The buffer is owned by the
    /// texture and shared across all clones of this `PooledTexture`, so callers that build
    /// a bind group every frame can reference it instead of recreating it. Matches the
    /// `vec2 {name}CoollabSize` UBO emitted by the ISF compiler.
    pub fn size_uniform_buffer(&self, device: &wgpu::Device) -> wgpu::Buffer {
        let mut slot = self.0.size_uniform_buffer.lock().unwrap(); // unwrap() is safe: nothing inside the lock can panic, so the Mutex can never be poisoned
        if let Some(buffer) = slot.as_ref() {
            return buffer.clone();
        }
        let width_in_pixels = self.0.texture.width() as f32;
        let height_in_pixels = self.0.texture.height() as f32;
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("PooledTexture size UBO"),
            contents: bytemuck::cast_slice(&[width_in_pixels, height_in_pixels]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        *slot = Some(buffer.clone());
        buffer
    }
}

/// Pool of reusable GPU textures.
/// Uses Arc reference counting to determine texture availability:
/// textures with strong_count == 1 (only the pool holds them) are available for reuse.
#[derive(Default, Debug)]
pub struct TexturePool {
    textures: Vec<PooledTexture>,
}

impl TexturePool {
    /// Returns an available texture from the pool if one matches, or creates a new one.
    pub fn acquire(&mut self, device: &wgpu::Device, spec: &TextureSpec) -> PooledTexture {
        for pooled in &self.textures {
            if Arc::strong_count(&pooled.0) == 1 // Note: `Arc::strong_count()` is safe here because execution is single-threaded.
                && pooled.width() == spec.size.width
                && pooled.height() == spec.size.height
                && pooled.format() == spec.format
                && pooled.usage().contains(spec.usage)
                && pooled.mip_level_count() == spec.mip_level_count
            {
                return pooled.clone();
            }
        }

        let index = self.textures.len();
        debug!(
            "Creating PooledTexture {index} ({}x{}, {:?})",
            spec.size.width, spec.size.height, spec.format
        );
        let label = format!("PooledTexture {index}");
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(&label),
            size: wgpu::Extent3d {
                width: spec.size.width,
                height: spec.size.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: spec.mip_level_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: spec.format,
            usage: spec.usage,
            view_formats: &[],
        });
        let pooled = PooledTexture(Arc::new(PooledTextureInner {
            texture,
            size_uniform_buffer: Mutex::new(None),
        }));
        self.textures.push(pooled.clone());
        pooled
    }

    /// Empty the pool entirely. Textures still held by others survive via Arc,
    /// but the pool no longer tracks them. They'll be freed when all refs are dropped.
    pub fn clear(&mut self) {
        debug!("Clearing texture pool ({} textures)", self.textures.len());
        self.textures.clear();
    }
}
