//! Who imports which module: the entries a module's change reaches, those that failed to load
//! read again by a reload.

use crate::EntryLocation;
use compiler::ModulePath;
use std::collections::{BTreeSet, HashMap, VecDeque};

/// What each entry of the library imports, an invalid one's included - its code imports them
/// though its file failed to load ([`crate::LibraryChange::Invalid`]) - and the entries importing
/// each module, each by its location: an invalid entry has no id. Kept by the library as entries
/// change; a snapshot of it is what code reading a batch of changes off the library's thread
/// finds the invalid importers of a changed module in, which the change may make load.
#[derive(Debug, Clone, Default)]
pub struct ImportIndex {
    /// Only the entries importing something.
    imports: HashMap<EntryLocation, Vec<ModulePath>>,
    /// `imports` reversed: what [`Self::importers_of`] follows.
    importers: HashMap<ModulePath, BTreeSet<EntryLocation>>,
    /// Those of `imports` whose file last failed to load.
    invalid: BTreeSet<EntryLocation>,
}

impl ImportIndex {
    /// What the code of the entry at `location` imports, as last recorded: none for one it has
    /// no record of.
    pub fn imports_of(&self, location: &EntryLocation) -> &[ModulePath] {
        self.imports.get(location).map_or(&[], Vec::as_slice)
    }

    /// Whether the entry at `location` imports `imports`, and is `invalid`, as last recorded.
    pub(crate) fn is_recorded(
        &self,
        location: &EntryLocation,
        imports: &[ModulePath],
        invalid: bool,
    ) -> bool {
        self.imports_of(location) == imports && self.invalid.contains(location) == invalid
    }

    /// Records that the entry at `location` imports `imports`, in place of what it imported
    /// before, and whether its file last failed to load.
    pub(crate) fn set(
        &mut self,
        location: &EntryLocation,
        imports: Vec<ModulePath>,
        invalid: bool,
    ) {
        self.forget(location);
        if imports.is_empty() {
            return;
        }
        if invalid {
            self.invalid.insert(location.clone());
        }
        for module in &imports {
            (self.importers.entry(module.clone()).or_default()).insert(location.clone());
        }
        self.imports.insert(location.clone(), imports);
    }

    /// Forgets what the entry at `location` imports.
    pub(crate) fn forget(&mut self, location: &EntryLocation) {
        self.invalid.remove(location);
        let Some(imports) = self.imports.remove(location) else {
            return;
        };
        for module in &imports {
            if let Some(importers) = self.importers.get_mut(module) {
                importers.remove(location);
                if importers.is_empty() {
                    self.importers.remove(module);
                }
            }
        }
    }

    /// The entries whose imports reach one of `modules`, directly or through other modules - a
    /// module importing one passes it on to its own importers, even one that never loaded.
    pub fn importers_of(&self, modules: &[ModulePath]) -> BTreeSet<EntryLocation> {
        let mut importers = BTreeSet::new();
        let mut reached: BTreeSet<ModulePath> = modules.iter().cloned().collect();
        let mut to_visit: VecDeque<ModulePath> = modules.iter().cloned().collect();
        while let Some(module) = to_visit.pop_front() {
            for importer in self.importers.get(&module).into_iter().flatten() {
                if !importers.insert(importer.clone()) {
                    continue;
                }
                if let Some(as_module) = importer.as_module()
                    && reached.insert(as_module.clone())
                {
                    to_visit.push_back(as_module);
                }
            }
        }
        importers
    }

    /// [`Self::importers_of`] whose file last failed to load: a change of one of `modules` may
    /// make them load. The others' versions move with the modules' (`SceneLibrary`), and their
    /// code is verified as it is compiled.
    pub fn invalid_importers_of(&self, modules: &[ModulePath]) -> BTreeSet<EntryLocation> {
        let mut importers = self.importers_of(modules);
        importers.retain(|importer| self.invalid.contains(importer));
        importers
    }
}
