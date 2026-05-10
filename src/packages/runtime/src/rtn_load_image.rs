// See `60-Lock Contention and Image Preloading.md`

use crate::prelude::*;

/// Runtime materialization of `RtnLoadImageDesc`. Caches its `ImageData` so a
/// graph that hasn't been touched in a while doesn't re-decode the file from
/// disk on every reactivation. See `Post-Mortems/60-Lock Contention and Image
/// Preloading.md`.
#[derive(Debug)]
pub struct RtnLoadImage {
    label: String,
    path: PathBuf, // TODO(LoadImage) should be a Variable, so that we can change it with OSC at runtime
    // TODO(LoadImage) if no one needs the CPU version of the image, we should release it's memory right after creating the GPU texture. It would be ideal if we knew at compile time for each node in which format.s it needs to produce its output
    #[allow(dead_code)] // TODO(LoadImage) wire up file watcher and reload when this is true
    is_hot_reloaded: bool,
    cached_image: Option<ImageData>,
}

impl RtnLoadImage {
    pub fn new(desc: &RtnLoadImageDesc) -> Self {
        let default = format!("LoadImage ({})", utils::display_filename(&desc.path));
        Self {
            label: match &desc.label {
                Some(desc_label) => format!("{default} {desc_label}"),
                None => default,
            },
            path: desc.path.clone(),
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
        let image_data = ctx.image_library.get_from_file(&self.path)?;
        self.cached_image = Some(image_data.clone());
        Ok(RuntimeData::Image(image_data))
    }

    fn preload(&mut self, image_library: &mut ImageLibrary) {
        if self.cached_image.is_some() {
            return;
        }
        match image_library.get_from_file(&self.path) {
            Ok(image_data) => self.cached_image = Some(image_data),
            Err(error) => {
                tracing::warn!("Failed to preload image '{}': {error}", self.path.display())
            }
        }
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        Ok(NodeVersion::DependsOn(
            ctx.image_library_version(&self.path)?,
        ))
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
