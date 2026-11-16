//! The files graphs read by path, and the version each is at: how many times
//! the app said it changed (`Runtime::files_changed`). A read whose bytes
//! nobody hashed is keyed by its file's version, so every simulation of the
//! runtime shares it, a recompile finds it, and a change reaches only the
//! reads of that file. The app's watcher feeds the versions: looking at a
//! file while keying would be I/O on the UI thread.

use crate::prelude::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use utils::lock;

/// Shared by every simulation of a runtime, and by its handles.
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
    /// Every resolved path keyed so far: what the app watches.
    read: BTreeSet<PathBuf>,
}

impl Files {
    pub(crate) fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub(crate) fn set_root(&mut self, root: &Path) {
        if self.root.as_deref() != Some(root) {
            self.root = Some(root.to_owned());
        }
    }

    /// `path`, relative to the root, or absolute as it is.
    pub(crate) fn resolve(&self, path: &Path) -> PathBuf {
        // Joining an absolute path gives it back as it is. Through its
        // components, so the app's paths and the graph's compare equal
        // whichever separators they were written with.
        let joined = self
            .root
            .as_deref()
            .map_or_else(|| path.to_owned(), |root| root.join(path));
        joined.components().collect()
    }

    /// The version of the file at `resolved`, which a read keys itself on,
    /// noted as read for the app to watch.
    pub(crate) fn version_read(&self, resolved: &Path) -> u64 {
        let mut versions = lock(&self.versions);
        if !versions.read.contains(resolved) {
            versions.read.insert(resolved.to_owned());
        }
        versions.by_path.get(resolved).copied().unwrap_or(0)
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

    /// Every resolved path keyed so far.
    pub(crate) fn read(&self) -> Vec<PathBuf> {
        lock(&self.versions).read.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_path_resolves_under_the_root_and_an_absolute_one_as_it_is() {
        let mut files = Files::default();
        files.set_root(Path::new("/root"));
        assert_eq!(
            files.resolve(Path::new("a/b.txt")),
            Path::new("/root/a/b.txt")
        );
        let absolute = std::env::temp_dir().join("c.txt");
        assert_eq!(files.resolve(&absolute), absolute);
    }

    /// A change reaches its own file alone, and moves the generation.
    #[test]
    fn a_change_moves_its_files_version_and_the_generation() {
        let files = Files::default();
        let (a, b) = (Path::new("/a.txt"), Path::new("/b.txt"));
        let before = (
            files.version_read(a),
            files.version_read(b),
            files.generation(),
        );
        files.changed([a.to_owned()]);
        assert_ne!(files.version_read(a), before.0);
        assert_eq!(files.version_read(b), before.1);
        assert_ne!(files.generation(), before.2);
    }
}
