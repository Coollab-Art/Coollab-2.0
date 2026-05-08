use std::path::Path;

/// Returns the trailing filename component of `path` (without parent directories),
/// falling back to the full path's display string if `path` has no filename
/// component (e.g. `..` or a root).
pub fn display_filename(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}
