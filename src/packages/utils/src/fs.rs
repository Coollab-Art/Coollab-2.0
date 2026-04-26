use std::path::Path;

/// Returns `true` if `path` is a readable directory containing at least one entry.
/// Returns `false` if the directory is empty, doesn't exist, or can't be read.
pub fn dir_has_entries(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_some())
}
