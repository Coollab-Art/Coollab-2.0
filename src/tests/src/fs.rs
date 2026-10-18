use crate::Result;
use colored::Colorize;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use utils::ResultExt;

/// Warns on any deletion that fails
pub fn remove_files_if(dir: &Path, should_remove: impl Fn(&OsStr) -> bool) {
    for (path, e) in utils::remove_files_if(dir, should_remove) {
        eprintln!(
            "{}: failed to delete '{}': {e}",
            "WARNING".yellow(),
            path.display()
        );
    }
}

/// Sorted so traversal order - and therefore any error or orphan we report -
/// doesn't depend on the filesystem's whim.
pub fn sorted_dir_entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let entries = std::fs::read_dir(dir)
        .with_context(|| format!("Failed to read '{}'", display_relative_path(dir)))?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry =
            entry.with_context(|| format!("Failed to read '{}'", display_relative_path(dir)))?;
        // Skip .DS_Store and friends.
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        paths.push(entry.path());
    }
    paths.sort();
    Ok(paths)
}

pub fn has_extension(path: &Path, extensions: &[impl AsRef<str>]) -> bool {
    extension(path).is_some_and(|ext| extensions.iter().any(|allowed| allowed.as_ref() == ext))
}

pub fn extension(path: &Path) -> Option<String> {
    path.extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
}

/// Path as shown in an error message: relative to the crate root when possible,
/// with `/` separators, so a message reads the way the docs write these paths
/// rather than quoting an absolute one with Windows' backslashes mixed in.
pub fn display_relative_path(path: &Path) -> String {
    display_path(
        path.strip_prefix(env!("CARGO_MANIFEST_DIR"))
            .unwrap_or(path),
    )
}

/// Path with `/` separators, the way the docs write these paths.
pub fn display_path(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}
