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
    /// The library each import of a path resolves in: its package's provider, the first library
    /// holding it. Derived from `held` whenever it changes.
    provided: HashMap<ModulePath, Library>,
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
            modules.hold(entry);
        }
        modules.derive_provided();
        modules
    }

    /// Adds the module entry `entry`, or replaces its text; nothing for another kind of entry.
    pub fn insert(&mut self, entry: &LibraryEntry) {
        self.hold(entry);
        self.derive_provided();
    }

    /// Removes the module at `path` of `library`, if it has it.
    pub fn remove(&mut self, library: Library, path: &ModulePath) {
        if let Some(by_library) = self.held.get_mut(path) {
            by_library.remove(&library);
            if by_library.is_empty() {
                self.held.remove(path);
            }
        }
        self.derive_provided();
    }

    fn hold(&mut self, entry: &LibraryEntry) {
        if let Some((library, path, text)) = entry.module() {
            let held = HeldModule {
                entry: entry.id.clone(),
                text: text.clone(),
            };
            (self.held.entry(path.clone()).or_default()).insert(library, held);
        }
    }

    /// Of each package, the first library holding it - the shipped one before the user's -
    /// provides its modules.
    fn derive_provided(&mut self) {
        let mut providers: HashMap<&str, Library> = HashMap::new();
        for (path, by_library) in &self.held {
            for library in by_library.keys() {
                let provider = providers.entry(path.package()).or_insert(*library);
                *provider = (*provider).min(*library);
            }
        }
        self.provided = (self.held.iter())
            .filter_map(|(path, by_library)| {
                let provider = *providers.get(path.package())?;
                by_library
                    .contains_key(&provider)
                    .then(|| (path.clone(), provider))
            })
            .collect();
    }

    /// The module an import of `path` resolves to: the one its package's provider holds.
    pub fn provided(&self, path: &ModulePath) -> Option<&HeldModule> {
        self.held.get(path)?.get(self.provided.get(path)?)
    }

    /// The packages two libraries hold, each with the libraries holding it, in order: the first
    /// provides it, the others are refused.
    pub fn packages_held_twice(&self) -> BTreeMap<String, BTreeSet<Library>> {
        let mut holders: BTreeMap<String, BTreeSet<Library>> = BTreeMap::new();
        for (path, by_library) in &self.held {
            (holders.entry(path.package().to_owned()).or_default()).extend(by_library.keys());
        }
        holders.retain(|_, libraries| libraries.len() > 1);
        holders
    }
}

/// A module's own imports resolve through the same packages.
impl ModuleResolver for LibraryModules {
    fn resolve(&self, path: &ModulePath) -> Result<Option<ResolvedModule<'_>>> {
        Ok(self.provided(path).map(|module| ResolvedModule {
            wgsl: module.text.to_string(),
            imports: Box::new(self),
        }))
    }
}
