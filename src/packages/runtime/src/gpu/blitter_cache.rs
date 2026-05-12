use crate::gpu::texture_blitter::{TextureBlitter, TextureBlitterBuilder};
use crate::prelude::*;

/// Cache of `TextureBlitter` instances keyed by `(format, filter)`.
/// `TextureBlitter::new` compiles a shader and creates a render pipeline; without
/// caching, every NDI readback or per-frame resize would rebuild both. Each cache
/// entry is wrapped in `Arc` so callers can hold a handle without re-locking.
#[derive(Debug, Default)]
pub struct BlitterCache {
    blitters: HashMap<(wgpu::TextureFormat, wgpu::FilterMode), Arc<TextureBlitter>>,
}

impl BlitterCache {
    /// Return a blitter for the given destination `format` and sampling `filter`,
    /// creating it on first request.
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
