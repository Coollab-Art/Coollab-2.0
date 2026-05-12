// See `60-Lock Contention and Image Preloading.md`

use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Runtime materialization of `RtnLoadImageDesc`. Caches its `ImageData` so a
/// graph that hasn't been touched in a while doesn't re-decode the file from
/// disk on every reactivation. See `Post-Mortems/60-Lock Contention and Image
/// Preloading.md`.
#[derive(Debug)]
pub struct RtnLoadImage {
    label: String,
    /// Cached canonicalize result. `Err` means the path could not be resolved
    /// at construction (e.g. file missing); `execute()` re-emits the stored
    /// message. Future OSC-driven path Variables will recompute this on path
    /// change.
    // TODO(LoadImage) source path should be a Variable so it can change via OSC at runtime
    canonical_path: std::result::Result<CanonicalizedPath, String>,
    // TODO(LoadImage) if no one needs the CPU version of the image, we should release it's memory right after creating the GPU texture. It would be ideal if we knew at compile time for each node in which format.s it needs to produce its output
    #[allow(dead_code)] // TODO(LoadImage) wire up file watcher and reload when this is true
    is_hot_reloaded: bool,
    cached_image: Option<ImageData>,
}

impl RtnLoadImage {
    pub fn new(desc: &RtnLoadImageDesc) -> Self {
        let default = format!("LoadImage ({})", utils::display_filename(&desc.path));
        let canonical_path = CanonicalizedPath::new(&desc.path).map_err(|e| e.to_string());
        Self {
            label: match &desc.label {
                Some(desc_label) => format!("{default} {desc_label}"),
                None => default,
            },
            canonical_path,
            is_hot_reloaded: desc.is_hot_reloaded,
            cached_image: None,
        }
    }
    // fn on_file_change() {
    //     current_image = load(path);
    //     version_number += 1;
    // }
}

impl RuntimeNode for RtnLoadImage {
    fn label(&self) -> &str {
        &self.label
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        if let Some(image_data) = &self.cached_image {
            return Ok(RuntimeData::Image(image_data.clone()));
        }
        let canonical_path = self.canonical_path.as_ref().map_err(|e| e.clone())?;
        let image_data = ctx.image_library.get_from_file(canonical_path)?;
        self.cached_image = Some(image_data.clone());
        Ok(RuntimeData::Image(image_data))
    }

    fn preload(&mut self, image_library: &mut ImageLibrary) {
        if self.cached_image.is_some() {
            return;
        }
        let Ok(canonical_path) = self.canonical_path.as_ref() else {
            return; // Real error will surface from execute().
        };
        match image_library.get_from_file(canonical_path) {
            Ok(image_data) => self.cached_image = Some(image_data),
            Err(error) => {
                tracing::warn!(
                    "Failed to preload image '{}': {error}",
                    canonical_path.display()
                )
            }
        }
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        // Hash the path itself, not just its library version: when the source
        // path becomes a Variable (future OSC support), two different paths
        // whose library entries happen to both be at version 0 would otherwise
        // look identical to the cache.
        let mut hasher = DefaultHasher::new();
        match &self.canonical_path {
            Ok(canonical_path) => {
                canonical_path.hash(&mut hasher);
                ctx.image_library_version(canonical_path).hash(&mut hasher);
            }
            Err(error) => error.hash(&mut hasher),
        }
        Ok(NodeVersion::DependsOn(hasher.finish()))
    }

    // fn setup() {
    //     create_file_watcher();
    // }

    // fn shut_down() {
    //     destroy_file_watcher();
    // }

    // fn has_changed() {}

    // fn version_number() {
    //     self.version_number
    // }
}
