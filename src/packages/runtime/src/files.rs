//! The files graphs read by path, and the version each is at: how many times
//! it was said to have changed (`Runtime::files_changed`). A read whose
//! bytes nobody hashed is keyed by its file's version, so every simulation of
//! the runtime shares it, a recompile finds it, and a change reaches only the
//! reads of that file (`246-File Versions.md`).

use crate::prelude::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use utils::{lexically_normal, lock};

/// The versions are shared by every simulation of a runtime and by its
/// handles; the root is the one the runtime had when it was cloned.
#[derive(Debug, Clone, Default)]
pub(crate) struct Files {
    /// What a relative path resolves against; `None`: the working directory.
    root: Option<PathBuf>,
    versions: Arc<Mutex<Versions>>,
}

#[derive(Debug, Default)]
struct Versions {
    /// By resolved path, how many times it changed; a file never said to
    /// have changed is at 0.
    by_path: HashMap<PathBuf, u64>,
    /// Moves at every change: what tells a call reading files that one may
    /// have moved (`ExternalLeaf::FileVersions`).
    generation: u64,
    /// Every file read with no content hash under the current root, by
    /// resolved path, with when it was last read.
    read: BTreeMap<PathBuf, SystemTime>,
    /// Moves when `read` gains a file.
    read_revision: u64,
}

impl Files {
    pub(crate) fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Sets the root, forgetting the files read under the previous one.
    pub(crate) fn set_root(&mut self, root: &Path) {
        if self.root.as_deref() == Some(root) {
            return;
        }
        self.root = Some(root.to_owned());
        let mut versions = lock(&self.versions);
        versions.read.clear();
        versions.read_revision += 1;
    }

    /// `path`, relative to the root, or absolute as it is, written the one
    /// way two spellings of it compare equal by: without `.` nor `..`
    /// (resolved lexically). Case is kept: on a case-insensitive file system,
    /// two spellings differing in case are two files here.
    pub(crate) fn resolve(&self, path: &Path) -> PathBuf {
        // Joining an absolute path gives it back as it is.
        let joined = self
            .root
            .as_deref()
            .map_or_else(|| path.to_owned(), |root| root.join(path));
        lexically_normal(&joined)
    }

    /// The file at `path` an op reads, identified by `content_hash` when it
    /// knows its bytes', else by the file's version and followed: what reads
    /// it learns it was read (`Runtime::files_read`).
    pub(crate) fn to_read(&self, path: &Path, content_hash: Option<u64>) -> FileToRead {
        let resolved = self.resolve(path);
        let (identity, followed_by) = match content_hash {
            Some(hash) => (FileIdentity::Hashed(hash), None),
            None => (
                FileIdentity::Version(self.version(&resolved)),
                Some(self.clone()),
            ),
        };
        FileToRead {
            resolved,
            identity,
            followed_by,
        }
    }

    /// The version of the file at `resolved`, which a read keys itself on.
    pub(crate) fn version(&self, resolved: &Path) -> u64 {
        lock(&self.versions)
            .by_path
            .get(resolved)
            .copied()
            .unwrap_or(0)
    }

    /// Notes that the file at `resolved` was read at `at`.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(
            dead_code,
            reason = "only a native read notes it: a browser reads no path"
        )
    )]
    pub(crate) fn note_read(&self, resolved: PathBuf, at: SystemTime) {
        let mut versions = lock(&self.versions);
        if versions.read.insert(resolved, at).is_none() {
            versions.read_revision += 1;
        }
    }

    /// Moves at every change.
    pub(crate) fn generation(&self) -> u64 {
        lock(&self.versions).generation
    }

    /// Notes that the files at `paths`, relative to the root or absolute,
    /// changed.
    pub(crate) fn changed(&self, paths: impl IntoIterator<Item = PathBuf>) {
        let resolved: Vec<PathBuf> = paths.into_iter().map(|path| self.resolve(&path)).collect();
        if resolved.is_empty() {
            return;
        }
        let mut versions = lock(&self.versions);
        for path in resolved {
            *versions.by_path.entry(path).or_default() += 1;
        }
        versions.generation += 1;
    }

    /// Every file read with no content hash under the current root,
    /// resolved, with when it was last read.
    pub(crate) fn read(&self) -> Vec<(PathBuf, SystemTime)> {
        lock(&self.versions)
            .read
            .iter()
            .map(|(path, at)| (path.clone(), *at))
            .collect()
    }

    /// Moves when [`Self::read`] gains a file.
    pub(crate) fn read_revision(&self) -> u64 {
        lock(&self.versions).read_revision
    }
}

/// A file an op reads by path ([`Files::to_read`]).
#[derive(Debug, Clone)]
#[cfg_attr(
    target_arch = "wasm32",
    expect(dead_code, reason = "a browser reads no path")
)]
pub(crate) struct FileToRead {
    /// Its path, resolved ([`Files::resolve`]).
    pub resolved: PathBuf,
    /// What tells its bytes from what they were: a new version of it is
    /// another file.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        expect(
            dead_code,
            reason = "only the video player, off in this build, reads it"
        )
    )]
    pub identity: FileIdentity,
    /// What its read is noted in, when it is followed by its version.
    followed_by: Option<Files>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FileIdentity {
    /// The hash of its bytes.
    Hashed(u64),
    /// Its version ([`Files::version`]).
    Version(u64),
}

impl FileToRead {
    /// What `read` makes of the file, its read noted when it is followed.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn read_with<T>(&self, read: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
        // Before reading: a save during the read is newer than what was read.
        let started = SystemTime::now();
        let read = read(&self.resolved)?;
        if let Some(files) = &self.followed_by {
            files.note_read(self.resolved.clone(), started);
        }
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two spellings of one file resolve to one path.
    #[test]
    fn a_path_resolves_without_its_dots() {
        let mut files = Files::default();
        files.set_root(Path::new("/root/project"));
        assert_eq!(
            files.resolve(Path::new("./../images/a.png")),
            files.resolve(Path::new("/root/images/a.png"))
        );
    }

    /// A change reaches its own file alone, and moves the generation.
    #[test]
    fn a_change_moves_its_files_version_and_the_generation() {
        let files = Files::default();
        let (a, b) = (Path::new("/a.txt"), Path::new("/b.txt"));
        let before = (files.version(a), files.version(b), files.generation());
        files.changed([a.to_owned()]);
        assert_ne!(files.version(a), before.0);
        assert_eq!(files.version(b), before.1);
        assert_ne!(files.generation(), before.2);
    }
}
