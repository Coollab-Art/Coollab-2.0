//! Who imports which module: the entries a module's change reaches, which a reload reads again.

use crate::LibraryEntryId;
use compiler::ModulePath;
use std::collections::{BTreeSet, HashMap, VecDeque};

/// What each entry of the library imports, an invalid one's included - its code imports them
/// though its file failed to load ([`crate::LibraryChange::Invalid`]) - and the entries importing
/// each module. Kept by the library as entries change; a snapshot of it is what code reading a
/// batch of changes off the library's thread finds the importers of a changed module in.
#[derive(Debug, Clone, Default)]
pub struct ImportIndex {
    /// Only the entries importing something.
    imports: HashMap<LibraryEntryId, Vec<ModulePath>>,
    /// `imports` reversed: what [`Self::importers_of`] follows.
    importers: HashMap<ModulePath, BTreeSet<LibraryEntryId>>,
}

impl ImportIndex {
    /// What the code of the entry `id` imports, as last recorded: none for one it has no record
    /// of.
    pub fn imports_of(&self, id: &LibraryEntryId) -> &[ModulePath] {
        self.imports.get(id).map_or(&[], Vec::as_slice)
    }

    /// Records that the entry `id` imports `imports`, in place of what it imported before.
    pub(crate) fn set(&mut self, id: &LibraryEntryId, imports: Vec<ModulePath>) {
        self.forget(id);
        if imports.is_empty() {
            return;
        }
        for module in &imports {
            (self.importers.entry(module.clone()).or_default()).insert(id.clone());
        }
        self.imports.insert(id.clone(), imports);
    }

    /// Forgets what the entry `id` imports.
    pub(crate) fn forget(&mut self, id: &LibraryEntryId) {
        let Some(imports) = self.imports.remove(id) else {
            return;
        };
        for module in &imports {
            if let Some(importers) = self.importers.get_mut(module) {
                importers.remove(id);
                if importers.is_empty() {
                    self.importers.remove(module);
                }
            }
        }
    }

    /// The entries whose imports reach one of `modules`, directly or through other modules - a
    /// module importing one passes it on to its own importers, even one that never loaded.
    pub fn importers_of(&self, modules: &[ModulePath]) -> BTreeSet<LibraryEntryId> {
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
}
