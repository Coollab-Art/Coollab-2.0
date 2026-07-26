use colored::Colorize;
use std::ffi::OsStr;
use std::path::Path;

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
