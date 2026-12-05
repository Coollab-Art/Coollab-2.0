//! The modules of the libraries: what a library entry's code imports from. Each library is a
//! package, and its modules are the `.wgsl` files under its `Modules/` folder, named by their
//! path there (`Modules/noise/value.wgsl` of the shipped library is `coollab::noise::value`). An
//! import names its package in full, so a user's Brick imports `coollab::...` as a shipped one
//! does. A module written once per variant is a folder of files (`compiler::ModuleVariant`): per
//! dimension `2d.wgsl` and `3d.wgsl`, per binding of a generic parameter `Angle.wgsl`, ...,
//! `Any.wgsl`, of which an import reads the one of its importer's dimension or binding. See
//! `313-Entry Ids and Packages.md`.

use crate::LibraryEntry;
use compiler::{
    GenericBindings, ModulePath, ModuleResolver, ModuleVariant, ResolvedModule, module_file_read_by,
};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use utils::Result;

/// The folder of a library holding its modules.
pub const MODULES_FOLDER: &str = "Modules";

/// Every module of the libraries, by path. A snapshot: what the library hands to code read off
/// its thread, and what that code keeps until it is composed.
#[derive(Debug, Clone, Default)]
pub struct LibraryModules {
    /// Each module's text, shared with its entry's source: never copied. By its path, then by the
    /// dimension its file is written for, `None` for a module of one file.
    texts: HashMap<ModulePath, BTreeMap<Option<ModuleVariant>, Arc<str>>>,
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
            (self.texts.entry(path.clone()).or_default())
                .insert(module.variant.clone(), module.text.clone());
        }
    }

    /// Removes the module at `path`, the file of `variant` of one written once per variant, if
    /// it has it.
    pub fn remove(&mut self, path: &ModulePath, variant: Option<ModuleVariant>) {
        if let Some(files) = self.texts.get_mut(path) {
            files.remove(&variant);
            if files.is_empty() {
                self.texts.remove(path);
            }
        }
    }
}

/// A module's own imports resolve through the same libraries, as its importer is bound.
impl ModuleResolver for LibraryModules {
    fn resolve(
        &self,
        path: &ModulePath,
        bindings: &GenericBindings,
    ) -> Result<Option<ResolvedModule<'_>>> {
        let files = (self.texts.get(path).into_iter().flatten())
            .map(|(written_for, text)| (written_for.clone(), text));
        let text = module_file_read_by(path, files, bindings)?;
        Ok(text.map(|text| ResolvedModule {
            wgsl: text.clone(),
            imports: Box::new(self),
        }))
    }
}
