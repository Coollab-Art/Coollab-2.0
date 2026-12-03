//! The modules of the libraries' packages: what a library entry's code imports from. A package is
//! a folder directly under a library's `Modules/` folder, named by it; a module, a `.wgsl` file
//! inside it, is named by its path there (`Modules/coollab/noise/value.wgsl` is
//! `coollab::noise::value`). Packages are namespaces: an import names its package in full, so the
//! libraries share them - a user's Brick imports `coollab::...` as a shipped one does - and two
//! packages of one name are refused, the shipped one kept. See `311-Packages and Namesakes.md`.

use crate::{Library, LibraryEntry, LibraryEntryId};
use compiler::{ModulePath, ModuleResolver, ResolvedModule};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use utils::Result;

/// The folder of a library holding its packages.
pub const MODULES_FOLDER: &str = "Modules";

/// The package a user's library starts with, created when missing, so they can find where to put
/// their modules.
pub const USER_PACKAGE: &str = "user";

/// Every module of the libraries' packages, by path, resolving each import as the library does:
/// of two packages of one name, the shipped one's. A snapshot: what the library hands to code read
/// off its thread, and what that code keeps until it is composed.
#[derive(Debug, Clone, Default)]
pub struct LibraryModules {
    /// Each module, by the library holding it: two libraries may hold a package of one name,
    /// which only one of them provides.
    held: HashMap<ModulePath, BTreeMap<Library, HeldModule>>,
    /// Each package, by the libraries holding it, with how many of its modules each holds: the
    /// first library - the shipped one before the user's - provides its modules.
    packages: HashMap<String, BTreeMap<Library, usize>>,
}

/// A module a library holds.
#[derive(Debug, Clone)]
pub struct HeldModule {
    pub entry: LibraryEntryId,
    /// Shared with its entry's source: never copied.
    pub text: Arc<str>,
}

impl LibraryModules {
    /// Those of the module entries among `entries`.
    pub fn of<'a>(entries: impl IntoIterator<Item = &'a LibraryEntry>) -> Self {
        let mut modules = Self::default();
        for entry in entries {
            modules.insert(entry);
        }
        modules
    }

    /// Adds the module entry `entry`, or replaces its text; nothing for another kind of entry.
    pub fn insert(&mut self, entry: &LibraryEntry) {
        let Some((library, path, text)) = entry.module() else {
            return;
        };
        let held = HeldModule {
            entry: entry.id.clone(),
            text: text.clone(),
        };
        let replaced = (self.held.entry(path.clone()).or_default()).insert(library, held);
        if replaced.is_none() {
            let package = self.packages.entry(path.package().to_owned()).or_default();
            *package.entry(library).or_default() += 1;
        }
    }

    /// Removes the module at `path` of `library`, if it has it.
    pub fn remove(&mut self, library: Library, path: &ModulePath) {
        let Some(by_library) = self.held.get_mut(path) else {
            return;
        };
        if by_library.remove(&library).is_none() {
            return;
        }
        if by_library.is_empty() {
            self.held.remove(path);
        }
        if let Some(package) = self.packages.get_mut(path.package()) {
            if let Some(count) = package.get_mut(&library) {
                *count -= 1;
                if *count == 0 {
                    package.remove(&library);
                }
            }
            if package.is_empty() {
                self.packages.remove(path.package());
            }
        }
    }

    /// The module an import of `path` resolves to: the one its package's provider holds.
    pub fn provided(&self, path: &ModulePath) -> Option<&HeldModule> {
        let provider = self.packages.get(path.package())?.keys().next()?;
        self.held.get(path)?.get(provider)
    }

    /// The packages two libraries hold, each with the libraries holding it, in order: the first
    /// provides it, the others are refused.
    pub fn packages_held_twice(&self) -> BTreeMap<String, BTreeSet<Library>> {
        (self.packages.iter())
            .filter(|(_, libraries)| libraries.len() > 1)
            .map(|(package, libraries)| (package.clone(), libraries.keys().copied().collect()))
            .collect()
    }
}

/// A module's own imports resolve through the same packages.
impl ModuleResolver for LibraryModules {
    fn resolve(&self, path: &ModulePath) -> Result<Option<ResolvedModule<'_>>> {
        Ok(self.provided(path).map(|module| ResolvedModule {
            wgsl: module.text.clone(),
            imports: Box::new(self),
        }))
    }
}
