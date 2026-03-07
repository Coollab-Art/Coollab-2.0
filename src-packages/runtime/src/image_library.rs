use crate::prelude::*;
use std::time::{Duration, Instant};
use tracing::debug;

const CLEANUP_INTERVAL: Duration = Duration::from_secs(1);
const EVICTION_DELAY: Duration = Duration::from_secs(10);

// TODO Also we can store the whole BindGroup, not just the texture, since the BindGroup will also have a uniform buffer with the width and height, which everyone will need (But they might use different samplers, we probably should create one BindGroup per sampler)

struct ImageEntry {
    image_data: ImageData,
    last_accessed: Instant,
    version: u64,
}

#[derive(Debug)]
struct FlatColorEntry {
    image_data: ImageData,
    last_accessed: Instant,
}

#[derive(Debug)]
pub struct ImageLibrary {
    entries: HashMap<PathBuf, ImageEntry>,
    /// Cache of 1x1 flat-color textures, keyed by RGBA bit patterns.
    flat_colors: HashMap<[u32; 4], FlatColorEntry>,
    last_cleanup: Instant,
}

impl Default for ImageLibrary {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            flat_colors: HashMap::new(),
            last_cleanup: Instant::now(),
        }
    }
}

impl ImageLibrary {
    /// Returns a cached image or loads it from disk.
    pub fn get_from_file(&mut self, path: &Path) -> Result<ImageData> {
        let canonical = std::fs::canonicalize(path)
            .map_err(|e| format!("Failed to canonicalize path '{}': {e}", path.display()))?;

        let now = Instant::now();

        if let Some(entry) = self.entries.get_mut(&canonical) {
            entry.last_accessed = now;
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
                last_accessed: now,
            },
        );
        Ok(image_data)
    }

    /// Returns a 1x1 flat-color image with the given RGBA values (0.0-1.0, sRGB, straight alpha). // TODO use a custom color type which supports all color spaces and alpha spaces
    pub fn get_flat_color(&mut self, r: f32, g: f32, b: f32, a: f32) -> ImageData {
        let key = [r.to_bits(), g.to_bits(), b.to_bits(), a.to_bits()];
        let now = Instant::now();
        self.flat_colors
            .entry(key)
            .and_modify(|entry| entry.last_accessed = now)
            .or_insert_with(|| {
                let pixel = image::Rgba([
                    (r * 255.).clamp(0., 255.) as u8,
                    (g * 255.).clamp(0., 255.) as u8,
                    (b * 255.).clamp(0., 255.) as u8,
                    (a * 255.).clamp(0., 255.) as u8,
                ]);
                FlatColorEntry {
                    image_data: ImageData::from_cpu(
                        CpuImage(Arc::new(image::DynamicImage::ImageRgba8(
                            image::RgbaImage::from_pixel(1, 1, pixel),
                        ))),
                        ColorSpace::Srgb,
                        DataOwnership::WontChange,
                    ),
                    last_accessed: now,
                }
            })
            .image_data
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

    /// Should be called every frame. Only actually runs eviction logic
    /// every CLEANUP_INTERVAL to avoid unnecessary work.
    pub fn maybe_cleanup(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.last_cleanup) < CLEANUP_INTERVAL {
            return;
        }
        self.last_cleanup = now;

        let should_evict = |last_accessed: Instant, image_data: &ImageData| {
            now.duration_since(last_accessed) > EVICTION_DELAY && image_data.ref_count() == 1
        };

        self.entries.retain(|path, entry| {
            if should_evict(entry.last_accessed, &entry.image_data) {
                debug!("Evicting image from library: {}", path.display());
                return false;
            }
            true
        });

        self.flat_colors.retain(|key, entry| {
            if should_evict(entry.last_accessed, &entry.image_data) {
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
            .field("last_accessed", &self.last_accessed)
            .field("ref_count", &self.image_data.ref_count())
            .finish()
    }
}
