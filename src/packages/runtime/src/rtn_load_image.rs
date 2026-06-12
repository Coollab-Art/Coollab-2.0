// See `60-Lock Contention and Image Preloading.md`

use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use values::prelude::{PathValue, Value, ValueWithMetadata};
use variables::prelude::VariableStore;

/// Runtime materialization of `RtnLoadImageDesc`. Caches its `ImageData` so a
/// graph that hasn't been touched in a while doesn't re-decode the file from
/// disk on every reactivation. See `60-Lock Contention and Image
/// Preloading.md`.
#[derive(Debug)]
pub struct RtnLoadImage {
    label: String,
    path_source: DataSource,
    // TODO(LoadImage) if no one needs the CPU version of the image, we should release it's memory right after creating the GPU texture. It would be ideal if we knew at compile time for each node in which format.s it needs to produce its output
    #[allow(dead_code)] // TODO(LoadImage) wire up file watcher and reload when this is true
    is_hot_reloaded: bool,
    /// The resolved path and its decoded image, kept so a re-execute with an
    /// unchanged path skips re-decoding. Invalidated when the resolved path differs.
    cached_image: Option<(CanonicalizedPath, ImageData)>,
}

impl RtnLoadImage {
    pub fn new(desc: &RtnLoadImageDesc) -> Self {
        let default = match &desc.path {
            DataSource::Constant(Value::Path(path)) => {
                format!("LoadImage ({})", utils::display_filename(path.raw()))
            }
            DataSource::Variable(id) => format!("LoadImage (variable {id})"),
            other => format!("LoadImage ({other:?})"),
        };
        Self {
            label: match &desc.label {
                Some(desc_label) => format!("{default} {desc_label}"),
                None => default,
            },
            path_source: desc.path.clone(),
            is_hot_reloaded: desc.is_hot_reloaded,
            cached_image: None,
        }
    }

    fn path_data<'a>(
        &'a self,
        variables: &'a dyn VariableStore,
    ) -> std::result::Result<&'a PathValue, String> {
        match &self.path_source {
            DataSource::Constant(Value::Path(path_data)) => Ok(path_data),
            DataSource::Variable(id) => {
                let named_variable = variables
                    .get(id)
                    .ok_or_else(|| format!("LoadImage: variable '{id}' not found"))?;
                match &named_variable.value {
                    ValueWithMetadata::Path(path_data, _) => Ok(path_data),
                    _ => Err(format!("LoadImage: variable '{id}' is not a Path")),
                }
            }
            other => Err(format!("LoadImage: path source {other:?} is not a path value")),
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
    fn execute(
        &mut self,
        _inputs: &[&VersionedData],
        ctx: &mut ExecutionContext,
    ) -> Result<Data> {
        let canonical_path = self.path_data(ctx.variables)?.canonical()?.clone();
        if let Some((cached_path, image_data)) = &self.cached_image
            && *cached_path == canonical_path
        {
            return Ok(Data::Image(image_data.clone()));
        }
        let image_data = ctx.image_library.get_from_file(&canonical_path)?;
        self.cached_image = Some((canonical_path, image_data.clone()));
        Ok(Data::Image(image_data))
    }

    fn preload(&mut self, image_library: &mut ImageLibrary) {
        if self.cached_image.is_some() {
            return;
        }
        // Only the constant path can be preloaded; a Variable path needs the
        // blackboard, which isn't available here, so it loads on first execute.
        let DataSource::Constant(Value::Path(path_data)) = &self.path_source else {
            return;
        };
        let Ok(canonical_path) = path_data.canonical() else {
            return; // Real error (if any) will surface from execute().
        };
        match image_library.get_from_file(canonical_path) {
            Ok(image_data) => self.cached_image = Some((canonical_path.clone(), image_data)),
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

    fn version(
        &self,
        _inputs: &[&VersionedData],
        ctx: &VersionContext,
    ) -> Result<NodeVersion> {
        let mut hasher = DefaultHasher::new();
        match &self.path_source {
            // Constant path: hash the path plus its library version, so two
            // different paths whose library entries happen to both be at version
            // 0 don't look identical to the cache.
            DataSource::Constant(Value::Path(path_data)) => match path_data.canonical() {
                Ok(canonical_path) => {
                    canonical_path.hash(&mut hasher);
                    ctx.image_library_version(canonical_path).hash(&mut hasher);
                }
                Err(error) => error.hash(&mut hasher),
            },
            // Variable path: hash only the path string (the variable's value),
            // NOT the library version. version() runs every frame against a
            // fresh blackboard snapshot, so resolving canonical() here to read
            // the library version would canonicalize every frame.
            // TODO(LoadImage) when implementing hot-reload: a content change to a
            // variable-bound path isn't picked up yet (only path-string changes
            // are), because we don't hash the library version here. Don't "fix"
            // it by canonicalizing in version() (per-frame I/O) - resolve the
            // per-frame canonicalize-vs-content-invalidation tradeoff deliberately.
            DataSource::Variable(id) => ctx.variable_hash(id).hash(&mut hasher),
            // A path that is neither a constant Path value nor a variable is a
            // compiler bug - the compiler should only ever wire one of those two.
            other => {
                return Err(format!(
                    "LoadImage path must come from a constant Path value or a variable, got {other:?}"
                )
                .into());
            }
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
