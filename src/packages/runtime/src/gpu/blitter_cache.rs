use crate::gpu::texture_blitter::TextureBlitter;
use crate::prelude::*;

/// Each cache entry is wrapped in `Arc` so callers can hold a handle without re-locking.
#[derive(Debug, Default)]
pub struct BlitterCache {
    blitters: HashMap<wgpu::TextureFormat, Arc<TextureBlitter>>,
}

impl BlitterCache {
    pub fn get_or_create(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> Arc<TextureBlitter> {
        self.blitters
            .entry(format)
            .or_insert_with(|| Arc::new(TextureBlitter::new(device, format)))
            .clone()
    }
}
