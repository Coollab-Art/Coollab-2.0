//! A module (`.wgsl` under a package's folder of a library's `Modules/`): plain WGSL whose items
//! Bricks and other modules import, never placed. Its own imports are at its top, in WESL's
//! syntax (`compiler::imported_modules`).
//!
//! A module may be written once per dimension, as a folder of two files, `2d.wgsl` and `3d.wgsl`
//! ([`written_for_dimension`]): `Modules/dimension/2d.wgsl` and `3d.wgsl` are the one module
//! `coollab::dimension`, whose importer reads the file of its own dimension.

use compiler::particles::Dimension;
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
    /// The dimension of the code reading it, for a file of a module written once per dimension;
    /// `None` for a module of one file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimension: Option<Dimension>,
}

/// The dimension a module's file is written for, by its name without the extension: `2d`, `3d`;
/// `None` for a module of one file (`317-Dimension Generic.md`).
pub fn written_for_dimension(file_stem: &str) -> Option<Dimension> {
    match file_stem {
        "2d" => Some(Dimension::Two),
        "3d" => Some(Dimension::Three),
        _ => None,
    }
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
            dimension: (path.file_stem().and_then(|stem| stem.to_str()))
                .and_then(written_for_dimension),
        })
    }

    /// None: a module is listed in no menu.
    fn declaration(&self) -> Result<EntryDeclaration> {
        Ok(EntryDeclaration::default())
    }
}

/// What the modules of the shipped library a test's Bricks import resolve through:
/// `coollab::random`, `coollab::dimension` - a file per dimension - and `coollab::particle_shape`,
/// read from the editor's resources as its library reads them.
#[cfg(any(test, feature = "test-support"))]
pub fn shipped_modules() -> compiler::SharedModuleResolver {
    compiler::SharedModuleResolver::new(ShippedModules)
}

#[cfg(any(test, feature = "test-support"))]
struct ShippedModules;

#[cfg(any(test, feature = "test-support"))]
impl compiler::ModuleResolver for ShippedModules {
    fn resolve(
        &self,
        path: &ModulePath,
        dimension: Option<Dimension>,
    ) -> Result<Option<compiler::ResolvedModule<'_>>> {
        let wgsl = match (path.to_string().as_str(), dimension) {
            ("coollab::random", _) => {
                include_str!("../../../../apps/editor/res/Library/Modules/random.wgsl")
            }
            ("coollab::particle_shape", _) => {
                include_str!("../../../../apps/editor/res/Library/Modules/particle_shape.wgsl")
            }
            ("coollab::dimension", Some(Dimension::Two)) => {
                include_str!("../../../../apps/editor/res/Library/Modules/dimension/2d.wgsl")
            }
            ("coollab::dimension", Some(Dimension::Three)) => {
                include_str!("../../../../apps/editor/res/Library/Modules/dimension/3d.wgsl")
            }
            ("coollab::dimension", None) => {
                return Err(utils::user_error!(
                    "`coollab::dimension` is imported by code of no dimension"
                ));
            }
            _ => return Ok(None),
        };
        Ok(Some(compiler::ResolvedModule {
            wgsl: Arc::from(wgsl),
            imports: Box::new(self),
        }))
    }
}
