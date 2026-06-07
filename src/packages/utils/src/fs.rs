use std::path::Path;

/// `false` (not an error) when the directory is empty, doesn't exist, or can't be read.
pub fn dir_has_entries(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_some())
}
