//! A module (`.wgsl` under a package's folder of a library's `Modules/`): plain WGSL whose items
//! Bricks and other modules import, never placed. Its own imports are at its top, in WESL's
//! syntax (`compiler::imported_modules`).
//!
//! A module may be written once per dimension, as a folder of files (`compiler::ModuleVariant`):
//! `Modules/dimension/2d.wgsl` and `3d.wgsl` are the one module
//! `coollab::dimension`, whose importer reads the file of its own dimension. `coollab::mix` is
//! no file: the composer writes it (`compiler`'s `wgsl_composer/mix.rs`).

use compiler::{ModulePath, ModuleVariant, imported_modules};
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
    /// What it is written for, for a file of a module written once per variant; `None` for a
    /// module of one file.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub variant: Option<ModuleVariant>,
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
            variant: (path.file_stem().and_then(|stem| stem.to_str()))
                .and_then(ModuleVariant::of_file_stem),
        })
    }

    /// None: a module is listed in no menu.
    fn declaration(&self) -> Result<EntryDeclaration> {
        Ok(EntryDeclaration::default())
    }
}

/// What the modules of the shipped library a test's Bricks import resolve through, read from the
/// editor's resources as its library reads them: `coollab::dimension` a file per dimension -
/// `coollab::mix` is none of them, the composer writing it.
#[cfg(any(test, feature = "test-support"))]
pub fn shipped_modules() -> compiler::SharedModuleResolver {
    use compiler::particles::Dimension;
    compiler::SharedModuleResolver::new(compiler::StaticModules(&[
        (
            "coollab::angle",
            None,
            include_str!("../../../../apps/editor/res/Library/Modules/angle.wgsl"),
        ),
        (
            "coollab::random",
            None,
            include_str!("../../../../apps/editor/res/Library/Modules/random.wgsl"),
        ),
        (
            "coollab::particle_shape",
            None,
            include_str!("../../../../apps/editor/res/Library/Modules/particle_shape.wgsl"),
        ),
        (
            "coollab::dimension",
            Some(ModuleVariant::Dimension(Dimension::Two)),
            include_str!("../../../../apps/editor/res/Library/Modules/dimension/2d.wgsl"),
        ),
        (
            "coollab::dimension",
            Some(ModuleVariant::Dimension(Dimension::Three)),
            include_str!("../../../../apps/editor/res/Library/Modules/dimension/3d.wgsl"),
        ),
        (
            "coollab::oklab",
            None,
            include_str!("../../../../apps/editor/res/Library/Modules/oklab.wgsl"),
        ),
        (
            "coollab::keyframe_table",
            None,
            include_str!("../../../../apps/editor/res/Library/Modules/keyframe_table.wgsl"),
        ),
    ]))
}
