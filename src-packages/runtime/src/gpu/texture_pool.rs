use crate::prelude::*;

/// Description of desired texture properties for pool matching.
pub struct TextureSpec {
    pub width: u32,
    pub height: u32,
    pub format: wgpu::TextureFormat,
    pub usage: wgpu::TextureUsages,
}

#[derive(Clone, Debug)]
pub struct PooledTexture(Arc<wgpu::Texture>);

impl PooledTexture {
    /// Create a PooledTexture wrapping a raw texture.
    /// Used for textures created outside the pool (e.g. CPU→GPU conversion).
    pub fn new(texture: wgpu::Texture) -> Self {
        Self(Arc::new(texture))
    }
}

impl std::ops::Deref for PooledTexture {
    type Target = wgpu::Texture;
    fn deref(&self) -> &wgpu::Texture {
        &self.0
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
                && pooled.width() == spec.width
                && pooled.height() == spec.height
                && pooled.format() == spec.format
                && pooled.usage().contains(spec.usage)
            {
                return pooled.clone();
            }
        }

        // No match found, create a new texture
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Pooled texture"),
            size: wgpu::Extent3d {
                width: spec.width,
                height: spec.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: spec.format,
            usage: spec.usage,
            view_formats: &[],
        });
        let pooled = PooledTexture(Arc::new(texture));
        self.textures.push(pooled.clone());
        pooled
    }

    /// Empty the pool entirely. Textures still held by others survive via Arc,
    /// but the pool no longer tracks them. They'll be freed when all refs are dropped.
    pub fn clear(&mut self) {
        self.textures.clear();
    }
}
