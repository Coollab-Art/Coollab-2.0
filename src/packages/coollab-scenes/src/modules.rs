//! The modules of the libraries' packages: what a library entry's code imports from. A package is
//! a folder directly under a library's `Modules/` folder, named by it; a module, a `.wgsl` file
//! inside it, is named by its path there (`Modules/coollab/noise/value.wgsl` is
//! `coollab::noise::value`). Packages are namespaces: an import names its package in full, so the
//! libraries share them - a user's Brick imports `coollab::...` as a shipped one does - and two
//! packages of one name are refused, the shipped one kept.

use crate::Library;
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
    /// Each module's text, by the library holding it: two libraries may hold a package of one
    /// name, which only one of them provides.
    modules: HashMap<ModulePath, BTreeMap<Library, Arc<str>>>,
}

impl LibraryModules {
    /// Adds the module at `path` of `library`, or replaces its text.
    pub fn insert(&mut self, library: Library, path: ModulePath, text: Arc<str>) {
        self.modules.entry(path).or_default().insert(library, text);
    }

    /// Removes the module at `path` of `library`, if it has it.
    pub fn remove(&mut self, library: Library, path: &ModulePath) {
        if let Some(by_library) = self.modules.get_mut(path) {
            by_library.remove(&library);
            if by_library.is_empty() {
                self.modules.remove(path);
            }
        }
    }

    /// The library providing the package `package`: the first one holding it, the shipped
    /// library before the user's; `None` when none holds it.
    pub fn provider_of(&self, package: &str) -> Option<Library> {
        (self.modules.iter())
            .filter(|(path, _)| path.package() == package)
            .flat_map(|(_, by_library)| by_library.keys().copied())
            .min()
    }

    /// The packages two libraries hold, each with the libraries holding it, in order: the first
    /// provides it, the others are refused.
    pub fn packages_held_twice(&self) -> BTreeMap<String, BTreeSet<Library>> {
        let mut holders: BTreeMap<String, BTreeSet<Library>> = BTreeMap::new();
        for (path, by_library) in &self.modules {
            (holders.entry(path.package().to_owned()).or_default()).extend(by_library.keys());
        }
        holders.retain(|_, libraries| libraries.len() > 1);
        holders
    }

    /// The text of the module at `path` its package's provider holds.
    fn provided(&self, path: &ModulePath) -> Option<&Arc<str>> {
        let provider = self.provider_of(path.package())?;
        self.modules.get(path)?.get(&provider)
    }
}

/// A module's own imports resolve through the same packages.
impl ModuleResolver for LibraryModules {
    fn resolve(&self, path: &ModulePath) -> Result<Option<ResolvedModule<'_>>> {
        Ok(self.provided(path).map(|text| ResolvedModule {
            wgsl: text.to_string(),
            imports: Box::new(self),
        }))
    }
}
