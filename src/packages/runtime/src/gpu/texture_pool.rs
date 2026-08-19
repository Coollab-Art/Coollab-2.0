use crate::prelude::*;
use tracing::debug;

pub fn max_mip_levels(size: ImageSize) -> u32 {
    // No zero guard needed: `ImageSize` is at least 1x1 by construction.
    let max_dim = size.width().max(size.height());
    (max_dim as f32).log2().floor() as u32 + 1
}

/// **Mipmap contract**: Any texture with `mip_level_count > 1` MUST have its mipmaps regenerated
/// after every write. Currently this happens in 2 places:
/// - `OpRenderPass::render()` (after rendering to a texture)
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

/// `Arc::strong_count == 1` is the pool's signal that the texture is available for reuse.
/// Cheap to clone.
#[derive(Clone, Debug)]
pub struct PooledTexture(Arc<PooledTextureInner>);

#[derive(Debug)]
struct PooledTextureInner {
    texture: wgpu::Texture,
}

impl std::ops::Deref for PooledTexture {
    type Target = wgpu::Texture;
    fn deref(&self) -> &wgpu::Texture {
        &self.0.texture
    }
}

/// A texture is available for reuse when only the pool holds it (`Arc::strong_count == 1`).
#[derive(Default, Debug)]
pub struct TexturePool {
    textures: Vec<PooledTexture>,
}

impl TexturePool {
    pub fn acquire(&mut self, device: &wgpu::Device, spec: &TextureSpec) -> PooledTexture {
        for pooled in &self.textures {
            if Arc::strong_count(&pooled.0) == 1 // Note: `Arc::strong_count()` is safe here because execution is single-threaded.
                && pooled.width() == spec.size.width()
                && pooled.height() == spec.size.height()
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
            spec.size.width(),
            spec.size.height(),
            spec.format
        );
        let label = format!("PooledTexture {index}");
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(&label),
            size: wgpu::Extent3d {
                width: spec.size.width(),
                height: spec.size.height(),
                depth_or_array_layers: 1,
            },
            mip_level_count: spec.mip_level_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: spec.format,
            usage: spec.usage,
            view_formats: &[],
        });
        let pooled = PooledTexture(Arc::new(PooledTextureInner { texture }));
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
