use crate::gpu::texture_blitter::{TextureBlitter, TextureBlitterBuilder};
use crate::prelude::*;

/// Each cache entry is wrapped in `Arc` so callers can hold a handle without re-locking.
#[derive(Debug, Default)]
pub struct BlitterCache {
    blitters: HashMap<(wgpu::TextureFormat, wgpu::FilterMode), Arc<TextureBlitter>>,
}

impl BlitterCache {
    pub fn get_or_create(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        filter: wgpu::FilterMode,
    ) -> Arc<TextureBlitter> {
        self.blitters
            .entry((format, filter))
            .or_insert_with(|| {
                Arc::new(
                    TextureBlitterBuilder::new(device, format)
                        .sample_type(filter)
                        .build(),
                )
            })
            .clone()
    }
}
