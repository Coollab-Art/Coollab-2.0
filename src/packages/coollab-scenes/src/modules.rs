//! The modules of the libraries: what a library entry's code imports from. Each library is a
//! package, and its modules are the `.wgsl` files under its `Modules/` folder, named by their
//! path there (`Modules/noise/value.wgsl` of the shipped library is `coollab::noise::value`). An
//! import names its package in full, so a user's Brick imports `coollab::...` as a shipped one
//! does. A module written once per dimension is a folder of two files, `2d.wgsl` and `3d.wgsl`,
//! of which an import reads the one of its importer's dimension. See
//! `313-Entry Ids and Packages.md`.

use crate::LibraryEntry;
use compiler::particles::Dimension;
use compiler::{ModulePath, ModuleResolver, ResolvedModule};
use std::collections::HashMap;
use std::sync::Arc;
use utils::{Result, user_error};

/// The folder of a library holding its modules.
pub const MODULES_FOLDER: &str = "Modules";

/// Every module of the libraries, by path. A snapshot: what the library hands to code read off
/// its thread, and what that code keeps until it is composed.
#[derive(Debug, Clone, Default)]
pub struct LibraryModules {
    /// Each module's text, shared with its entry's source: never copied. By its path and the
    /// dimension of its file, for a module written once per dimension.
    texts: HashMap<(ModulePath, Option<Dimension>), Arc<str>>,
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
        if let Some((path, module)) = entry.module() {
            (self.texts).insert((path.clone(), module.dimension), module.text.clone());
        }
    }

    /// Removes the module at `path`, the file of `dimension` of one written once per dimension,
    /// if it has it.
    pub fn remove(&mut self, path: &ModulePath, dimension: Option<Dimension>) {
        self.texts.remove(&(path.clone(), dimension));
    }
}

/// A module's own imports resolve through the same libraries, in the dimension of its importer.
impl ModuleResolver for LibraryModules {
    fn resolve(
        &self,
        path: &ModulePath,
        dimension: Option<Dimension>,
    ) -> Result<Option<ResolvedModule<'_>>> {
        let text = match self.texts.get(&(path.clone(), None)) {
            Some(text) => Some(text),
            None => match dimension {
                Some(dimension) => self.texts.get(&(path.clone(), Some(dimension))),
                None if (self.texts.keys()).any(|(written, _)| written == path) => {
                    return Err(user_error!(
                        "`{path}`, written once per dimension, is imported by code of no dimension"
                    )
                    .fix("import it from code naming a ValueType without its dimension, which a placement binds to one"));
                }
                None => None,
            },
        };
        Ok(text.map(|text| ResolvedModule {
            wgsl: text.clone(),
            imports: Box::new(self),
        }))
    }
}
