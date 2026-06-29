use crate::prelude::*;
use tracing::debug;

// TODO(Image) Also we can store the whole BindGroup, not just the texture, since the BindGroup will also have a uniform buffer with the width and height, which everyone will need (But they might use different samplers, we probably should create one BindGroup per sampler)

struct ImageEntry {
    image_data: ImageData,
    version: u64,
}

#[derive(Debug, Default)]
pub struct ImageLibrary {
    entries: HashMap<CanonicalizedPath, ImageEntry>,
    /// Cache of flat-color images, keyed by RGBA bit patterns and size. Keying on
    /// size lets the many same-color fallbacks (transparent/magenta unwired ISF
    /// inputs) share one render-size texture instead of allocating one each.
    /// See `103-FlatColor Output Size Pin.md`.
    flat_colors: HashMap<([u32; 4], ImageSize), ImageData>,
}

impl ImageLibrary {
    /// Returns a cached image or loads it from disk. Off the per-frame hot
    /// path (only called on cache miss / preload).
    pub fn get_from_file(&mut self, canonical_path: &CanonicalizedPath) -> Result<ImageData> {
        if let Some(entry) = self.entries.get(canonical_path) {
            return Ok(entry.image_data.clone());
        }

        debug!("Loading image from disk: {}", canonical_path.display());
        let image = load_image(canonical_path)?;
        let image_data = ImageData::from_cpu(image, ColorSpace::Srgb, DataOwnership::WontChange);
        self.entries.insert(
            canonical_path.clone(),
            ImageEntry {
                image_data: image_data.clone(),
                version: 0,
            },
        );
        Ok(image_data)
    }

    /// Returns a `size`-sized flat-color image with the given RGBA values (0.0-1.0, sRGB, straight alpha). // TODO(Image) use a custom color type which supports all color spaces and alpha spaces
    // TODO(Perf) for large uniforms, clear a GPU texture to the color instead of
    // allocating + uploading a full CPU image.
    pub fn get_flat_color(&mut self, r: f32, g: f32, b: f32, a: f32, size: ImageSize) -> ImageData {
        let key = ([r.to_bits(), g.to_bits(), b.to_bits(), a.to_bits()], size);
        self.flat_colors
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
                        image::RgbaImage::from_pixel(size.width, size.height, pixel),
                    ))),
                    ColorSpace::Srgb,
                    DataOwnership::WontChange,
                )
            })
            .clone()
    }

    /// Returns the version of a cached image, or `0` if not loaded yet (the
    /// version any image gets on its first load).
    // TODO(Image) when hot reload lands, change this so "no entry" and
    // "entry just inserted" produce different versions (e.g. start new
    // entries at 1, or return Option<u64>). Otherwise the
    // file-missing -> file-appears transition won't invalidate downstream
    // caches.
    pub fn version(&self, canonical_path: &CanonicalizedPath) -> u64 {
        self.entries
            .get(canonical_path)
            .map(|entry| entry.version)
            .unwrap_or(0)
    }

    /// Evict entries that no one else references (ref_count == 1 means only the library holds it).
    /// Nodes that need their images to stay alive hold their own clone (e.g. `OpLoadImage::cached_image`).
    /// See `60-Lock Contention and Image Preloading.md`.
    pub fn maybe_cleanup(&mut self) {
        self.entries.retain(|path, entry| {
            if entry.image_data.ref_count() == 1 {
                debug!("Evicting image from library: {}", path.display());
                return false;
            }
            true
        });

        self.flat_colors.retain(|key, image_data| {
            if image_data.ref_count() == 1 {
                debug!("Evicting flat color from library: {:?}", key);
                return false;
            }
            true
        });
    }
}

fn load_image(path: &Path) -> Result<CpuImage> {
    let image =
        image::open(path).map_err(|e| format!("Failed to load image '{}': {e}", path.display()))?;
    // No flipv(): wgpu textures have Y=0 at top, matching image file convention.
    // The Y-flip for OpenGL-convention shaders is handled in the sampling functions (IMG_NORM_PIXEL, IMG_PIXEL).
    Ok(CpuImage(Arc::new(image)))
}

impl std::fmt::Debug for ImageEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageEntry")
            .field("version", &self.version)
            .field("ref_count", &self.image_data.ref_count())
            .finish()
    }
}
