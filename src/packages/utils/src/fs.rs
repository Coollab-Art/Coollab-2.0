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
    let folder = create_parent_folder(path)?;
    // Dropped unpersisted on any failure below, which removes it.
    let mut temporary = tempfile::NamedTempFile::new_in(folder)
        .with_context(|| format!("Failed to create a file in '{}'", folder.display()))
        .fix("check the folder is writable, or choose another one")?;
    temporary
        .write_all(bytes)
        .with_context(|| format!("Failed to write '{}'", path.display()))
        .fix("check there is space left on the disk")?;
    persist_while_locked(temporary, path)
        .with_context(|| format!("Failed to replace '{}'", path.display()))
        .fix("check the file is not open elsewhere")?;
    Ok(())
}

/// Copies the file at `from` over `path`, like [`write_atomically`]: a copy
/// cut short leaves the file that was there, never half of the new one. The
/// file is copied by the OS, never held in memory.
pub fn copy_atomically(from: &Path, path: &Path) -> crate::Result<()> {
    let folder = create_parent_folder(path)?;
    let temporary = tempfile::NamedTempFile::new_in(folder)
        .with_context(|| format!("Failed to create a file in '{}'", folder.display()))
        .fix("check the folder is writable, or choose another one")?;
    std::fs::copy(from, temporary.path())
        .with_context(|| format!("Failed to copy '{}'", from.display()))
        .fix("check the file is still there and the disk has space left")?;
    persist_while_locked(temporary, path)
        .with_context(|| format!("Failed to replace '{}'", path.display()))
        .fix("check the file is not open elsewhere")?;
    Ok(())
}

/// Creates the folder `path` goes in, if it does not exist, and returns it.
pub fn create_parent_folder(path: &Path) -> crate::Result<&Path> {
    let folder = match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    create_folder(folder).fix("choose another folder")?;
    Ok(folder)
}

/// `std::fs::create_dir_all`, but a folder that already exists is a success
/// whatever the error: on a read-only volume macOS refuses to make an existing
/// folder with `EROFS`, which `create_dir_all` only forgives as
/// `AlreadyExists`, so it fails on a folder that is there (a macOS app run
/// from its download is on such a volume).
#[expect(clippy::disallowed_methods, reason = "the one wrapper of it")]
pub fn create_folder(path: &Path) -> crate::Result<()> {
    match std::fs::create_dir_all(path) {
        Err(_) if path.is_dir() => Ok(()),
        result => {
            result.with_context(|| format!("could not create the folder '{}'", path.display()))
        }
    }
}

/// The bytes of the file at `path`; `None` when there is none. Tries again
/// for a moment while another process holds it, like [`write_atomically`].
pub fn read_file(path: &Path) -> crate::Result<Option<Vec<u8>>> {
    crate::debug_assert_off_ui_thread("reading a file");
    match read_while_locked(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error)
            .with_context(|| format!("Failed to read '{}'", path.display()))
            .fix("check the file is readable"),
    }
}

/// How long to wait between two attempts on a locked file: under a second in
/// all, so a lock that stays is reported rather than waited on.
const LOCK_PAUSES_IN_MILLISECONDS: [u64; 4] = [20, 60, 180, 400];

/// Renames `temporary` over `path`, trying again for a moment while `path` is
/// held by someone else: a sync client (OneDrive, Dropbox) holds a file while
/// it uploads it, and Windows then refuses to replace it.
fn persist_while_locked(
    mut temporary: tempfile::NamedTempFile,
    path: &Path,
) -> std::io::Result<()> {
    for pause in LOCK_PAUSES_IN_MILLISECONDS {
        match temporary.persist(path) {
            Ok(_) => return Ok(()),
            Err(error) if is_locked(&error.error) => {
                temporary = error.file;
                std::thread::sleep(std::time::Duration::from_millis(pause));
            }
            Err(error) => return Err(error.error),
        }
    }
    temporary
        .persist(path)
        .map(|_| ())
        .map_err(|error| error.error)
}

fn read_while_locked(path: &Path) -> std::io::Result<Vec<u8>> {
    while_locked(|| std::fs::read(path))
}

/// [`crate::stable_hash_of_bytes`] of the file at `path`, read a piece at a
/// time so a big video is never held in memory; `None` when there is none.
/// Tries again for a moment while another process holds it, like
/// [`read_file`].
pub fn hash_file(path: &Path) -> crate::Result<Option<u64>> {
    use std::io::Read;
    let hash = || -> std::io::Result<u64> {
        let mut file = while_locked(|| std::fs::File::open(path))?;
        let mut hasher = crate::StableHasher::new();
        let mut buffer = vec![0; 1 << 16];
        loop {
            match file.read(&mut buffer)? {
                0 => return Ok(hasher.finish()),
                read => hasher.write(&buffer[..read]),
            }
        }
    };
    match hash() {
        Ok(hash) => Ok(Some(hash)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error)
            .with_context(|| format!("Failed to read '{}'", path.display()))
            .fix("check the file is readable"),
    }
}

/// `attempt`, tried again for a moment while the file it opens is held by
/// another process.
fn while_locked<T>(mut attempt: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    for pause in LOCK_PAUSES_IN_MILLISECONDS {
        match attempt() {
            Err(error) if is_locked(&error) => {
                std::thread::sleep(std::time::Duration::from_millis(pause));
            }
            result => return result,
        }
    }
    attempt()
}

/// Whether `error` is Windows saying another process holds the file, which
/// goes away. Elsewhere a denied write is a real permission problem, reported
/// at once.
fn is_locked(error: &std::io::Error) -> bool {
    // `ERROR_ACCESS_DENIED` (replacing a file another process has open),
    // `ERROR_SHARING_VIOLATION` and `ERROR_LOCK_VIOLATION`.
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    const LOCK_VIOLATION: i32 = 33;
    cfg!(windows)
        && matches!(
            error.raw_os_error(),
            Some(ACCESS_DENIED | SHARING_VIOLATION | LOCK_VIOLATION)
        )
}

/// `false` when the directory is empty; a directory that is missing or can't
/// be read is an error, not an empty one.
pub fn dir_has_entries(path: &Path) -> Result<bool> {
    let mut entries = std::fs::read_dir(path)
        .with_context(|| format!("Failed to read the directory '{}'", path.display()))?;
    Ok(entries.next().is_some())
}

/// The entries of `folder`, sorted; none when it does not exist.
pub fn dir_entries(folder: &Path) -> Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Failed to read the directory '{}'", folder.display()));
        }
    };
    let mut paths = entries
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()
        .with_context(|| format!("Failed to read the directory '{}'", folder.display()))?;
    paths.sort();
    Ok(paths)
}

/// Whether `path` is a file the OS or a sync client adds to the folders it
/// shows or syncs (Google Drive's `desktop.ini`, Finder's `.DS_Store`), which
/// nobody chose to put there.
pub fn is_os_or_sync_metadata(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(OsStr::to_str) else {
        return false;
    };
    ["desktop.ini", "thumbs.db", ".ds_store", "icon\r"].contains(&name.to_lowercase().as_str())
        // The resource forks macOS writes beside each file on a foreign disk.
        || name.starts_with("._")
}

/// The wall clock, in whole seconds since 1970: what this machine and others
/// compare times written in files with. `0` on a clock set before 1970.
pub fn now_unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Removes a file, or a directory and everything in it; one already gone is
/// no failure.
pub fn remove_if_exists(path: &Path) -> Result<()> {
    match remove_path(path) {
        Err(_) if !path.exists() => Ok(()),
        result => result,
    }
}

/// Removes a file, or a directory and everything in it.
pub fn remove_path(path: &Path) -> Result<()> {
    if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
    .with_context(|| format!("Failed to remove '{}'", path.display()))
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
