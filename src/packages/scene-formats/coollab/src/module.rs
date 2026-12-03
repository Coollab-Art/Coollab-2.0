//! A module (`.wgsl` under a package's folder of a library's `Modules/`): plain WGSL whose items
//! Bricks and other modules import, never placed. Its own imports are at its top, in WESL's
//! syntax (`compiler::imported_modules`).

use compiler::{ModulePath, imported_modules};
use scene_format::{EntryDeclaration, FileFormat, ReadBy};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use utils::{Result, ResultExt, without_bom};

/// A module file as a library entry holds it and a project copies it: its text, reading no other
/// file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ModuleText {
    pub text: Arc<str>,
}

impl ModuleText {
    /// The modules it imports, each once: no import resolved, no naga parse.
    pub fn imported_modules(&self) -> Result<Vec<ModulePath>> {
        imported_modules(&self.text)
    }
}

impl FileFormat for ModuleText {
    fn extensions() -> Vec<&'static str> {
        vec!["wgsl"]
    }

    /// The modules it imports are entries of their own, which its holder resolves.
    fn reads() -> Vec<(&'static str, ReadBy)> {
        Vec::new()
    }

    // TODO(Web) a file the user picked reaches a browser build as bytes, not a path.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(
            clippy::disallowed_methods,
            reason = "reading from a path is the TODO(Web) above"
        )
    )]
    fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read '{}'", path.display()))?;
        Ok(Self {
            text: Arc::from(without_bom(&text)),
        })
    }

    /// None: a module is listed in no menu.
    fn declaration(&self) -> Result<EntryDeclaration> {
        Ok(EntryDeclaration::default())
    }
}
