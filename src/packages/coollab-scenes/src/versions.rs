use crate::source::hash_serialized;
use crate::{LibraryEntry, SceneLibrary};
use compiler::ModulePath;
use slots::LibraryEntryId;
use std::collections::BTreeMap;

/// The versions a batch of changes moved ([`SceneLibrary::apply`]), as they were just before it:
/// each entry's and each module's whose version changed, `None` for one the library lacked - one
/// whose id changed, or a module added. Empty for a batch changing no version: a sidecar
/// changing only the metadata.
#[derive(Debug, Default)]
pub struct VersionsBefore {
    entries: BTreeMap<LibraryEntryId, Option<u64>>,
    modules: BTreeMap<ModulePath, Option<u64>>,
}

impl VersionsBefore {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.modules.is_empty()
    }

    /// The version the entry of `id` had just before the batch: `library`'s, after it, unless
    /// the batch moved it.
    pub fn entry_version(&self, id: &LibraryEntryId, library: &SceneLibrary) -> Option<u64> {
        match self.entries.get(id) {
            Some(before) => *before,
            None => library.find(id).map(LibraryEntry::version_hash),
        }
    }

    /// [`SceneLibrary::version_hash_importing`], as it was just before the batch.
    pub fn version_hash_importing(
        &self,
        source_hash: u64,
        imports: &[ModulePath],
        library: &SceneLibrary,
    ) -> u64 {
        let imported = (imports.iter())
            .map(|path| match self.modules.get(path) {
                Some(before) => *before,
                None => library.module_version(path),
            })
            .collect();
        combined_version(source_hash, imported)
    }
}

/// Each entry's version by its id, and each module's by its path: what a batch compares.
pub(crate) struct Versions {
    pub(crate) entries: BTreeMap<LibraryEntryId, u64>,
    pub(crate) modules: BTreeMap<ModulePath, u64>,
}

impl Versions {
    /// What moved from `self` to `now`, as it was in `self`.
    pub(crate) fn moved_to(self, now: Versions) -> VersionsBefore {
        VersionsBefore {
            entries: moved(self.entries, now.entries),
            modules: moved(self.modules, now.modules),
        }
    }
}

/// The keys of `before` and `after` whose values differ, each with its value in `before`.
fn moved<Key: Ord>(
    before: BTreeMap<Key, u64>,
    mut after: BTreeMap<Key, u64>,
) -> BTreeMap<Key, Option<u64>> {
    let mut moved = BTreeMap::new();
    for (key, version) in before {
        if after.remove(&key) != Some(version) {
            moved.insert(key, Some(version));
        }
    }
    moved.extend(after.into_keys().map(|key| (key, None)));
    moved
}

/// `source_hash`, alone for code importing nothing, else with the versions of the modules it
/// imports, `None` for one missing.
pub(crate) fn combined_version(source_hash: u64, imported: Vec<Option<u64>>) -> u64 {
    if imported.is_empty() {
        source_hash
    } else {
        hash_serialized(&(source_hash, imported))
    }
}

/// The version of a module whose files are of versions `variants`: its one file's, else theirs
/// combined - the two files of one written once per dimension. `None` for no file.
pub(crate) fn version_of_variants(mut variants: impl Iterator<Item = u64>) -> Option<u64> {
    let first = variants.next()?;
    Some(combined_version(first, variants.map(Some).collect()))
}
