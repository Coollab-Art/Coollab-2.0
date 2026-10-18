//! Telling a running process from a dead one by a file it keeps locked. The
//! OS releases the lock however the process ends - a crash, an abort, a
//! kill - so "nobody holds it" means "not running", with no process id to
//! look up and none to be fooled by when the system reuses it.

use crate::{Error, Result, ResultExt};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

/// A lock file held for as long as this value lives. Dropping it, or the
/// process ending, releases the lock; [`RunningLock::release`] also
/// deletes the file.
pub struct RunningLock {
    path: PathBuf,
    file: File,
}

impl RunningLock {
    /// Creates the file at `path` and locks it. Fails on a filesystem that
    /// refuses locks (some network shares).
    pub fn acquire(path: &Path) -> Result<Self> {
        let file = File::create(path)
            .with_context(|| format!("could not create the lock file '{}'", path.display()))?;
        file.try_lock()
            .map_err(|error| Error::from(std::io::Error::from(error)))
            .with_context(|| format!("could not lock the lock file '{}'", path.display()))?;
        Ok(Self {
            path: path.to_owned(),
            file,
        })
    }

    /// Releases the lock and deletes the file: nothing is left for a later
    /// [`is_lock_held`] to find.
    pub fn release(self) {
        let Self { path, file } = self;
        // Closed first: Windows deletes no file that is still open.
        drop(file);
        // Gone already: nothing to undo.
        let _ = std::fs::remove_file(path);
    }
}

/// Whether a running process holds the lock file at `path`. A file that is
/// missing, or that nothing holds, is not held. One that can't even be
/// opened is taken as held: a caller wrongly told "running" leaves a file
/// behind, one wrongly told "dead" deletes a live process's files.
pub fn is_lock_held(path: &Path) -> bool {
    match OpenOptions::new().read(true).write(true).open(path) {
        Ok(file) => file.try_lock().is_err(),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_is_held_until_released_or_dropped() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.lock");
        assert!(!is_lock_held(&path));

        let lock = RunningLock::acquire(&path).unwrap();
        assert!(is_lock_held(&path));
        lock.release();
        assert!(!is_lock_held(&path) && !path.exists());

        // As a process that ends without releasing: the file stays, unheld.
        drop(RunningLock::acquire(&path).unwrap());
        assert!(path.exists() && !is_lock_held(&path));
    }
}
