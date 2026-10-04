//! Files the editor writes on the user's behalf - an exported image. Native
//! only: in a browser a path names nothing, and the web Editor's storage is
//! still to be designed (`188-Web Editor.md`), so there every write is
//! unsupported.

use std::path::Path;
use utils::Result;

/// Writes `bytes` to `path`, replacing whatever file is there.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = native::open(
        path,
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true),
    )?;
    native::write_all(&mut file, path, bytes)
}

/// Writes `bytes` to a new file at `path`, refusing if one exists. The open
/// itself checks, so a file created since an earlier [`exists`] is not
/// replaced either.
#[cfg(not(target_arch = "wasm32"))]
pub fn create_new_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = native::open(
        path,
        std::fs::OpenOptions::new().write(true).create_new(true),
    )?;
    native::write_all(&mut file, path, bytes).inspect_err(|_| {
        // Ours, since `create_new` made it: half written, it would pass for
        // an export.
        let _ = std::fs::remove_file(path);
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub fn exists(path: &Path) -> bool {
    path.exists()
}

// TODO(Web) a download, named after the path's file name.
#[cfg(target_arch = "wasm32")]
pub fn write_file(_path: &Path, _bytes: &[u8]) -> Result<()> {
    Err(utils::unsupported_in_browser!("Exporting to a file"))
}

#[cfg(target_arch = "wasm32")]
pub fn create_new_file(path: &Path, bytes: &[u8]) -> Result<()> {
    write_file(path, bytes)
}

/// A download never replaces anything.
#[cfg(target_arch = "wasm32")]
pub fn exists(_path: &Path) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::fs::{File, OpenOptions};
    use std::io::{ErrorKind, Write};
    use std::path::Path;
    use utils::Result;

    /// Creates the missing folders first.
    pub fn open(path: &Path, options: &OpenOptions) -> Result<File> {
        if let Some(folder) = path
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
        {
            std::fs::create_dir_all(folder).map_err(|error| {
                format!(
                    "Failed to create the folder '{}': {error} - choose another folder",
                    folder.display()
                )
            })?;
        }
        options.open(path).map_err(|error| {
            match error.kind() {
                ErrorKind::AlreadyExists => format!(
                    "'{}' already exists - choose another path, or replace it",
                    path.display()
                ),
                _ => format!(
                    "Failed to open '{}' for writing: {error} - check the folder is writable, or choose another one",
                    path.display()
                ),
            }
            .into()
        })
    }

    pub fn write_all(file: &mut File, path: &Path, bytes: &[u8]) -> Result<()> {
        file.write_all(bytes).map_err(|error| {
            format!(
                "Failed to write '{}': {error} - check there is space left on the disk",
                path.display()
            )
            .into()
        })
    }
}

/// An empty folder of its own under the temp folder, for a test that writes
/// files. Per process, so two test runs at once don't empty each other's.
#[cfg(test)]
pub fn scratch_folder(name: &str) -> std::path::PathBuf {
    let folder = std::env::temp_dir()
        .join(format!("coollab-editor-tests-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The promise `preview.export_image` makes: it never replaces a file.
    #[test]
    fn creating_a_new_file_refuses_an_existing_one_and_leaves_it_unchanged() {
        let path = scratch_folder("create_new").join("image.png");
        create_new_file(&path, b"first").unwrap();
        assert!(create_new_file(&path, b"second").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
    }

    #[test]
    fn writing_replaces_an_existing_file_and_creates_missing_folders() {
        let path = scratch_folder("write").join("nested").join("image.png");
        write_file(&path, b"first").unwrap();
        write_file(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
    }
}
