use crate::Result;
use std::path::{Path, PathBuf};

/// Returns the trailing filename component of `path` (without parent directories),
/// falling back to the full path's display string if `path` has no filename
/// component (e.g. `..` or a root).
pub fn display_filename(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// A path that has been resolved through `std::fs::canonicalize`: absolute,
/// existed at the time of construction, and symlink-resolved. The newtype is
/// the type-level proof — there is no `From<PathBuf>` and no public field, so
/// the only way to obtain one is via `new`, which performs the syscall.
///
/// Use as a cache key when "two different spellings of the same file must share
/// one entry": callers canonicalize once and store the result, downstream lookups
/// receive `&CanonicalizedPath` and skip the syscall.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CanonicalizedPath(PathBuf);

impl CanonicalizedPath {
    /// Canonicalize `path`. Returns an error if the file does not exist or the
    /// OS cannot resolve the path through symlinks.
    pub fn new(path: &Path) -> Result<Self> {
        std::fs::canonicalize(path)
            .map(Self)
            .map_err(|e| format!("Failed to canonicalize path '{}': {e}", path.display()).into())
    }

    /// Borrow as a `&Path` (also available through `Deref` and `AsRef<Path>`).
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl std::ops::Deref for CanonicalizedPath {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for CanonicalizedPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}
