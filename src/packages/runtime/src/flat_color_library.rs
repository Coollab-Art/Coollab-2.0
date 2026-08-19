use crate::prelude::*;
use tracing::debug;

/// Cache of flat-color images, keyed by RGBA bit patterns and size. Keying on
/// size lets the many same-color fallbacks (transparent/magenta unwired ISF
/// inputs) share one render-size texture instead of allocating one each.
/// See `103-FlatColor Output Size Pin.md`.
//
// TODO(Runtime) this cache is a wart. Its one graph-node caller
// (`OpFlatColorImage`) will be covered for free once the optimize phase
// deduplicates identical nodes, and it is version-gated anyway. What keeps it
// alive is two *non-node* callers that hit it every frame: `OpSwitcher`'s
// empty-subgraph fallback and `Executor`'s no-output fallback. Both are
// degenerate paths that want a proper design (see the comment above the latter);
// once they have one, delete this type. See `148-Load Image Split.md`, which
// deleted this library's other half (the path -> ImageData cache).
#[derive(Debug, Default)]
pub struct FlatColorLibrary {
    entries: HashMap<([u32; 4], ImageSize), ImageData>,
}

impl FlatColorLibrary {
    /// Returns a `size`-sized flat-color image with the given RGBA values (0.0-1.0, sRGB, straight alpha). // TODO(Image) use a custom color type which supports all color spaces and alpha spaces
    // TODO(Perf) for large uniforms, clear a GPU texture to the color instead of
    // allocating + uploading a full CPU image.
    pub fn get(&mut self, r: f32, g: f32, b: f32, a: f32, size: ImageSize) -> ImageData {
        let key = ([r.to_bits(), g.to_bits(), b.to_bits(), a.to_bits()], size);
        self.entries
            .entry(key)
            .or_insert_with(|| {
                let pixel = image::Rgba([
                    (r * 255.).clamp(0., 255.) as u8,
                    (g * 255.).clamp(0., 255.) as u8,
                    (b * 255.).clamp(0., 255.) as u8,
                    (a * 255.).clamp(0., 255.) as u8,
                ]);
                ImageData::from_cpu(
                    CpuImage(Arc::new(image::DynamicImage::ImageRgba8(
                        image::RgbaImage::from_pixel(size.width(), size.height(), pixel),
                    ))),
                    ColorSpace::Srgb,
                )
            })
            .clone()
    }

    /// Evict entries that no one else references (ref_count == 1 means only the library holds it).
    pub fn maybe_cleanup(&mut self) {
        self.entries.retain(|key, image_data| {
            if image_data.ref_count() == 1 {
                debug!("Evicting flat color from library: {:?}", key);
                return false;
            }
            true
        });
    }
}
