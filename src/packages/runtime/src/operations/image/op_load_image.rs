// See `90-LoadImage Path Pin and Preload Context.md` and `60-Lock Contention and Image Preloading.md`

use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use values::prelude::Value;

#[derive(Debug, Clone)]
pub struct OpLoadImageDesc {
    pub label: Option<String>,
    pub path: InputPin<DtyPath>,
    // TODO(LoadImage) wire up file watcher and reload when this is true
    pub is_hot_reloaded: bool,
}

impl OpLoadImageDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.path.from]
    }
}

/// Runtime materialization of `OpLoadImageDesc`. Caches its `ImageData` so a
/// graph that hasn't been touched in a while doesn't re-decode the file from
/// disk on every reactivation. See `60-Lock Contention and Image
/// Preloading.md`.
#[derive(Debug)]
pub struct OpLoadImage {
    desc: OpLoadImageDesc,
    /// The resolved path and its decoded image, kept so a re-execute with an
    /// unchanged path skips re-decoding. Invalidated when the resolved path differs.
    cached_image: Option<(CanonicalizedPath, ImageData)>,
}

impl OpLoadImage {
    pub fn new(desc: &OpLoadImageDesc) -> Self {
        Self {
            desc: desc.clone(),
            cached_image: None,
        }
    }
}

impl Operation for OpLoadImage {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("LoadImage")
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let Value::Path(path) = ctx.resolve_value(self.desc.path.from)? else {
            return Err("LoadImage path pin must resolve to a Path".into());
        };
        let canonical_path = path.canonical()?.clone();
        if let Some((cached_path, image_data)) = &self.cached_image
            && *cached_path == canonical_path
        {
            return Ok(vec![Data::Image(image_data.clone())]);
        }
        let image_data = ctx.image_library.get_from_file(&canonical_path)?;
        self.cached_image = Some((canonical_path, image_data.clone()));
        Ok(vec![Data::Image(image_data)])
    }

    fn preload(&mut self, ctx: &mut PreloadContext) {
        if self.cached_image.is_some() {
            return;
        }
        // A pin we can't resolve yet (e.g. a variable not on the blackboard) is
        // not preloaded; it loads on first execute.
        let Ok(Value::Path(path)) = ctx.resolve_value(self.desc.path.from) else {
            return;
        };
        let Ok(canonical_path) = path.canonical() else {
            return; // Real error (if any) will surface from execute().
        };
        let canonical_path = canonical_path.clone();
        match ctx.image_library.get_from_file(&canonical_path) {
            Ok(image_data) => self.cached_image = Some((canonical_path, image_data)),
            Err(error) => {
                tracing::warn!(
                    "Failed to preload image '{}': {error}",
                    canonical_path.display()
                )
            }
        }
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        // Reuse the shared input hashing (the path pin), then fold in the
        // external dependency the inputs don't capture: for a constant path, the
        // image-library version, so a hot-reloaded file (same path, new content)
        // invalidates the cache. A variable path can't be canonicalized per-frame
        // without disk I/O (version() runs per-frame against a fresh snapshot).
        let mut hasher = DefaultHasher::new();
        ctx.hash_inputs(&self.desc.inputs(), &mut hasher)?;
        if let OutputPinRef::Source(index) = self.desc.path.from
            && let Source::Constant(Value::Path(path)) = ctx.inputs.source(index)?
            && let Ok(canonical_path) = path.canonical()
        {
            ctx.image_library_version(canonical_path).hash(&mut hasher);
        }
        Ok(OpVersion::DependsOn(hasher.finish()))
    }
}
