#[cfg(not(target_arch = "wasm32"))]
use std::io::IsTerminal;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use url::Url;

/// Its extension, lowercased - what tells a file's kind whatever the case it
/// was saved with; `None` without one.
pub fn extension_lowercase(path: &Path) -> Option<String> {
    Some(path.extension()?.to_string_lossy().to_lowercase())
}

/// Falls back to the full path's display string when `path` has no filename
/// component (e.g. `..` or a root).
pub fn display_filename(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// Renders `path` as an OSC 8 terminal hyperlink, so terminals that support
/// OSC 8 (VSCode's integrated terminal, iTerm2, ...) make it clickable even when
/// the path contains spaces. The link text is the path's `display()` string.
///
/// Falls back to the bare `display()` string when stdout is not a terminal (CI
/// logs, pipes, file redirects), so the raw escape bytes never leak into
/// non-interactive output.
#[cfg(not(target_arch = "wasm32"))] // A browser has no terminal
pub fn file_link_in_terminal(path: &Path) -> String {
    let text = path.display().to_string();
    if !std::io::stdout().is_terminal() {
        return text;
    }
    match file_uri(path) {
        Some(uri) => format!("\x1b]8;;{uri}\x1b\\{text}\x1b]8;;\x1b\\"),
        None => text,
    }
}

/// The `file://` URL for `path` (percent-encoded, per RFC 8089), or `None` if
/// the path cannot be resolved to an absolute path. Correctly handles Windows
/// drive letters and UNC shares, and non-UTF-8 components on Unix.
#[cfg(not(target_arch = "wasm32"))] // `Url::from_file_path` doesn't exist there
pub fn file_uri(path: &Path) -> Option<String> {
    let absolute = std::path::absolute(path).ok()?;
    Url::from_file_path(&absolute).ok().map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn display_filename_returns_trailing_component() {
        let path = PathBuf::from("foo/bar/baz.txt");
        assert_eq!(display_filename(&path), "baz.txt");
    }

    #[test]
    fn display_filename_handles_single_component() {
        let path = PathBuf::from("baz.txt");
        assert_eq!(display_filename(&path), "baz.txt");
    }

    #[test]
    fn display_filename_falls_back_for_dotdot() {
        let path = PathBuf::from("..");
        // No file_name() component, fall back to the full display.
        assert_eq!(display_filename(&path), "..");
    }
}
