//! Files the editor writes on the user's behalf - an exported image, a
//! timing trace. Native
//! only: in a browser a path names nothing, and the web Editor's storage is
//! still to be designed (`188-Web Editor.md`), so there every write is
//! unsupported.

use std::path::Path;
use utils::Result;

/// Writes `bytes` to `path`, replacing whatever file is there - atomically,
/// so a failed write never leaves a truncated file behind - and creating
/// the folders it needs.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    utils::create_parent_folder(path)?;
    utils::write_atomically(path, bytes)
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
    use utils::{AlreadyExists, Error, Result, ResultExt, user_error};

    /// Creates the missing folders first.
    pub fn open(path: &Path, options: &OpenOptions) -> Result<File> {
        if let Some(folder) = path
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
        {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("Failed to create the folder '{}'", folder.display()))
                .fix("choose another folder")?;
        }
        options.open(path).map_err(|error| match error.kind() {
            ErrorKind::AlreadyExists => user_error!("'{}' already exists", path.display())
                .fix("choose another path, or replace it")
                .attach(AlreadyExists {
                    path: path.to_owned(),
                }),
            _ => Error::from(error)
                .context(format!("Failed to open '{}' for writing", path.display()))
                .fix("check the folder is writable, or choose another one"),
        })
    }

    pub fn write_all(file: &mut File, path: &Path, bytes: &[u8]) -> Result<()> {
        file.write_all(bytes)
            .with_context(|| format!("Failed to write '{}'", path.display()))
            .fix("check there is space left on the disk")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The promise `render.export_image` makes: it never replaces a file.
    #[test]
    fn creating_a_new_file_refuses_an_existing_one_and_leaves_it_unchanged() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("image.png");
        create_new_file(&path, b"first").unwrap();
        assert!(create_new_file(&path, b"second").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
    }

    #[test]
    fn writing_replaces_an_existing_file_and_creates_missing_folders() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("nested").join("image.png");
        write_file(&path, b"first").unwrap();
        write_file(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
    }
}
