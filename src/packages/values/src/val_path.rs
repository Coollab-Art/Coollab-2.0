// See `83-Node Parameters as Variables.md` for why canonicalization is memoized here.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use utils::CanonicalizedPath;

/// A filesystem path variable value that memoizes its canonicalization, so
/// every consumer shares one `canonicalize` syscall instead of redoing it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(from = "PathBuf", into = "PathBuf")]
pub struct PathValue {
    raw: PathBuf,
    canonical: OnceLock<Result<CanonicalizedPath, String>>,
}

impl PathValue {
    pub fn new(raw: impl Into<PathBuf>) -> Self {
        Self {
            raw: raw.into(),
            canonical: OnceLock::new(),
        }
    }

    /// The path exactly as entered (un-canonicalized). This is what to show the
    /// user (their spelling, not a resolved symlink) and what to hash; use
    /// `canonical()` only when you actually need to touch the file.
    pub fn raw(&self) -> &Path {
        &self.raw
    }

    /// The canonicalized path, computed once on first call and memoized. Errors
    /// (with a stored message) if the file couldn't be resolved.
    pub fn canonical(&self) -> Result<&CanonicalizedPath, String> {
        self.canonical
            .get_or_init(|| CanonicalizedPath::new(&self.raw).map_err(|e| e.to_string()))
            .as_ref()
            .map_err(|error| error.clone())
    }

    /// Drop the memoized canonicalization so the next `canonical()` recomputes.
    /// Needed because canonicalization isn't pure - a file can appear or vanish.
    // TODO(LoadImage) call this from the file-watcher once hot-reload is wired up.
    pub fn invalidate(&mut self) {
        self.canonical = OnceLock::new();
    }
}

/// Identity is the raw path; the memo is a derived cache, irrelevant to equality
/// and hashing (and `OnceLock` isn't `Hash` anyway).
///
/// WARNING: equality is by the *as-entered* string, NOT "points to the same
/// file". Two spellings of one file (`foo.png` vs `./foo.png` vs a symlink)
/// compare UNEQUAL here. That's deliberate: `Eq`/`Hash` must be pure, cheap,
/// total, and stable, but canonicalization is filesystem I/O - fallible (the
/// file may not exist) and time-varying (it can appear/vanish), so basing
/// equality on it would make `==`/`hash()` do a syscall and flip over time,
/// corrupting any HashMap key or the `version()` cache that hashes a `Source`.
/// If you genuinely need same-file comparison, compare `canonical()` explicitly
/// (and handle its `Result`) - don't reach for `==`. (`ImageLibrary` already
/// dedups decodes by canonical path, so different spellings still share one decode.)
impl PartialEq for PathValue {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}
impl Eq for PathValue {}
impl std::hash::Hash for PathValue {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        self.raw.hash(hasher);
    }
}

impl Clone for PathValue {
    fn clone(&self) -> Self {
        let canonical = OnceLock::new();
        if let Some(value) = self.canonical.get() {
            let _ = canonical.set(value.clone());
        }
        Self {
            raw: self.raw.clone(),
            canonical,
        }
    }
}

impl From<PathBuf> for PathValue {
    fn from(raw: PathBuf) -> Self {
        Self::new(raw)
    }
}
impl From<PathValue> for PathBuf {
    fn from(data: PathValue) -> Self {
        data.raw
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct PathMetadata {
    pub default: PathBuf,
}

impl PathMetadata {
    pub fn default_value(&self) -> PathValue {
        PathValue::new(self.default.clone())
    }
}
