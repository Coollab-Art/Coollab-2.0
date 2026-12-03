//! The modules of the libraries: what a library entry's code imports from. Each library is a
//! package, and its modules are the `.wgsl` files under its `Modules/` folder, named by their
//! path there (`Modules/noise/value.wgsl` of the shipped library is `coollab::noise::value`). An
//! import names its package in full, so a user's Brick imports `coollab::...` as a shipped one
//! does. See `311-Packages and Namesakes.md`.

use crate::LibraryEntry;
use compiler::{ModulePath, ModuleResolver, ResolvedModule};
use std::collections::HashMap;
use std::sync::Arc;
use utils::Result;

/// The folder of a library holding its modules.
pub const MODULES_FOLDER: &str = "Modules";

/// Every module of the libraries, by path. A snapshot: what the library hands to code read off
/// its thread, and what that code keeps until it is composed.
#[derive(Debug, Clone, Default)]
pub struct LibraryModules {
    /// Each module's text, shared with its entry's source: never copied.
    texts: HashMap<ModulePath, Arc<str>>,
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
        if let Some((path, text)) = entry.module() {
            self.texts.insert(path.clone(), text.clone());
        }
    }

    /// Removes the module at `path`, if it has it.
    pub fn remove(&mut self, path: &ModulePath) {
        self.texts.remove(path);
    }
}

/// A module's own imports resolve through the same libraries.
impl ModuleResolver for LibraryModules {
    fn resolve(&self, path: &ModulePath) -> Result<Option<ResolvedModule<'_>>> {
        Ok(self.texts.get(path).map(|text| ResolvedModule {
            wgsl: text.clone(),
            imports: Box::new(self),
        }))
    }
}
