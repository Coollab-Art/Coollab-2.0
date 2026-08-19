use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// `false` (not an error) when the directory is empty, doesn't exist, or can't be read.
pub fn dir_has_entries(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_some())
}

/// Delete every direct entry of `dir` whose file name satisfies `should_remove`.
/// Returns the entries it failed to delete, so the caller can report them; an
/// unreadable `dir` is treated as empty (no error). Non-recursive.
#[must_use = "deletion failures are returned, not reported - handle them or the errors are lost"]
pub fn remove_files_if(
    dir: &Path,
    should_remove: impl Fn(&OsStr) -> bool,
) -> Vec<(PathBuf, std::io::Error)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut failures = Vec::new();
    for entry in entries.flatten() {
        if should_remove(&entry.file_name())
            && let Err(e) = std::fs::remove_file(entry.path())
        {
            failures.push((entry.path(), e));
        }
    }
    failures
}
