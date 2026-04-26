use crate::prelude::*;
use tracing::debug;

// TODO Also we can store the whole BindGroup, not just the texture, since the BindGroup will also have a uniform buffer with the width and height, which everyone will need (But they might use different samplers, we probably should create one BindGroup per sampler)

struct ImageEntry {
    image_data: ImageData,
    version: u64,
}

#[derive(Debug)]
pub struct ImageLibrary {
    entries: HashMap<PathBuf, ImageEntry>,
    /// Cache of 1x1 flat-color textures, keyed by RGBA bit patterns.
    flat_colors: HashMap<[u32; 4], ImageData>,
}

impl Default for ImageLibrary {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            flat_colors: HashMap::new(),
        }
    }
}

impl ImageLibrary {
    /// Returns a cached image or loads it from disk.
    pub fn get_from_file(&mut self, path: &Path) -> Result<ImageData> {
        let canonical = std::fs::canonicalize(path)
            .map_err(|e| format!("Failed to canonicalize path '{}': {e}", path.display()))?;

        if let Some(entry) = self.entries.get(&canonical) {
            return Ok(entry.image_data.clone());
        }

        debug!("Loading image from disk: {}", canonical.display());
        let image = load_image(&canonical)?;
        let image_data = ImageData::from_cpu(image, ColorSpace::Srgb, DataOwnership::WontChange);
        self.entries.insert(
            canonical,
            ImageEntry {
                image_data: image_data.clone(),
                version: 0,
            },
        );
        Ok(image_data)
    }

    /// Returns a 1x1 flat-color image with the given RGBA values (0.0-1.0, sRGB, straight alpha). // TODO use a custom color type which supports all color spaces and alpha spaces
    pub fn get_flat_color(&mut self, r: f32, g: f32, b: f32, a: f32) -> ImageData {
        let key = [r.to_bits(), g.to_bits(), b.to_bits(), a.to_bits()];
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
                        image::RgbaImage::from_pixel(1, 1, pixel),
                    ))),
                    ColorSpace::Srgb,
                    DataOwnership::WontChange,
                )
            })
            .clone()
    }

    /// Returns the version of a cached image.
    /// For future use with persistent caching / hot-reload.
    pub fn version(&self, path: &Path) -> Result<u64> {
        let canonical = std::fs::canonicalize(path)
            .map_err(|e| format!("Failed to canonicalize path '{}': {e}", path.display()))?;
        Ok(
            self.entries
                .get(&canonical)
                .map(|entry| entry.version)
                .unwrap_or(0), // Return 0 for images not yet loaded, it's the first version that the image will have as soon as we load it
        )
    }

    /// Evict entries that no one else references (ref_count == 1 means only the library holds it).
    /// Nodes that need their images to stay alive hold their own clone (e.g. `RtnLoadImage::cached_image`).
    /// See `62-Lock Contention and Image Preloading.md`.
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
