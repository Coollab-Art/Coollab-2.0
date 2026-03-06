use crate::prelude::*;
use std::time::{Duration, Instant};
use tracing::debug;

const CLEANUP_INTERVAL: Duration = Duration::from_secs(1);
const EVICTION_DELAY: Duration = Duration::from_secs(10);

// TODO Also we can store the whole BindGroup, not just the texture, since the BindGroup will also have a uniform buffer with the width and height, which everyone will need (But they might use different samplers, we probably should create one BindGroup per sampler)

struct ImageEntry {
    image: CpuImage,
    version: u64,
    last_accessed: Instant,
}

#[derive(Debug)]
pub struct ImageLibrary {
    entries: HashMap<PathBuf, ImageEntry>,
    last_cleanup: Instant,
}

impl Default for ImageLibrary {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            last_cleanup: Instant::now(),
        }
    }
}

impl ImageLibrary {
    /// Returns a cached image or loads it from disk.
    pub fn get(&mut self, path: &Path) -> Result<CpuImage> {
        let canonical = std::fs::canonicalize(path)
            .map_err(|e| format!("Failed to canonicalize path '{}': {e}", path.display()))?;

        let now = Instant::now();

        if let Some(entry) = self.entries.get_mut(&canonical) {
            entry.last_accessed = now;
            return Ok(entry.image.clone());
        }

        debug!("Loading image from disk: {}", canonical.display());
        let image = load_image(&canonical)?;
        self.entries.insert(
            canonical,
            ImageEntry {
                image: image.clone(),
                version: 0,
                last_accessed: now,
            },
        );
        Ok(image)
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

        self.entries.retain(|path, entry| {
            let elapsed = now.duration_since(entry.last_accessed);
            let ref_count = Arc::strong_count(&entry.image.0);
            let should_evict = elapsed > EVICTION_DELAY && ref_count == 1;
            if should_evict {
                debug!("Evicting image from library: {}", path.display());
            }
            !should_evict
        });
    }
}

fn load_image(path: &Path) -> Result<CpuImage> {
    let image = image::open(path)
        .map_err(|e| format!("Failed to load image '{}': {e}", path.display()))?;
    // No flipv(): wgpu textures have Y=0 at top, matching image file convention.
    // The Y-flip for OpenGL-convention shaders is handled in the sampling functions (IMG_NORM_PIXEL, IMG_PIXEL).
    Ok(CpuImage(Arc::new(image)))
}

impl std::fmt::Debug for ImageEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageEntry")
            .field("version", &self.version)
            .field("last_accessed", &self.last_accessed)
            .field("ref_count", &Arc::strong_count(&self.image.0))
            .finish()
    }
}
