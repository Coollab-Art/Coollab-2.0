use crate::{Result, ResultExt};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Attached to the error of a write that refused to replace a file, so the
/// caller can offer to replace it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlreadyExists {
    pub path: PathBuf,
}

/// Writes `bytes` to `path`, replacing whatever file is there, through a
/// temporary file in the same folder renamed over it: a write that fails
/// halfway (disk full) leaves the file that was there, never a truncated
/// one, and two writers of the same path never share a temporary file.
pub fn write_atomically(path: &Path, bytes: &[u8]) -> crate::Result<()> {
    use std::io::Write;
    let folder = match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(folder)
        .with_context(|| format!("Failed to create the folder '{}'", folder.display()))
        .fix("choose another folder")?;
    // Dropped unpersisted on any failure below, which removes it.
    let mut temporary = tempfile::NamedTempFile::new_in(folder)
        .with_context(|| format!("Failed to create a file in '{}'", folder.display()))
        .fix("check the folder is writable, or choose another one")?;
    temporary
        .write_all(bytes)
        .with_context(|| format!("Failed to write '{}'", path.display()))
        .fix("check there is space left on the disk")?;
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("Failed to replace '{}'", path.display()))
        .fix("check the file is not open elsewhere")?;
    Ok(())
}

/// `false` when the directory is empty; a directory that is missing or can't
/// be read is an error, not an empty one.
pub fn dir_has_entries(path: &Path) -> Result<bool> {
    let mut entries = std::fs::read_dir(path)
        .with_context(|| format!("Failed to read the directory '{}'", path.display()))?;
    Ok(entries.next().is_some())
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
