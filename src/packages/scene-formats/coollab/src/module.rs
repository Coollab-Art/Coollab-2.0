//! A module (`.wgsl` under a package's folder of a library's `Modules/`): plain WGSL whose items
//! Bricks and other modules import, never placed. Its own imports are at its top, in WESL's
//! syntax (`compiler::imported_modules`).
//!
//! A module may be written once per dimension, as a folder of files (`compiler::module_file_dimension`):
//! `Modules/dimension/2d.wgsl` and `3d.wgsl` are the one module
//! `coollab::dimension`, whose importer reads the file of its own dimension.
//! The compiler's own modules, `builtin::mix` among them, are no library's (`compiler`'s `builtin_modules`).

use compiler::{ModulePath, imported_modules, module_file_dimension};
use scene_format::{EntryDeclaration, FileFormat, ReadBy};
use serde::{Deserialize, Serialize};
use slots::Dimension;
use std::path::Path;
use std::sync::Arc;
use utils::{Result, ResultExt, without_bom};

/// A module file as a library entry holds it and a project copies it: its text, reading no other
/// file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ModuleText {
    pub text: Arc<str>,
    /// The dimension it is written for, for a file of a module written once per dimension; `None` for a
    /// module of one file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimension: Option<Dimension>,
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
                .and_then(module_file_dimension),
        })
    }

    /// None: a module is listed in no menu.
    fn declaration(&self) -> Result<EntryDeclaration> {
        Ok(EntryDeclaration::default())
    }
}

/// What the modules of the shipped library a test's Bricks import resolve through, read from the
/// editor's resources as its library reads them: `coollab::dimension` a file per dimension.
#[cfg(any(test, feature = "test-support"))]
pub fn shipped_modules() -> compiler::SharedModuleResolver {
    compiler::SharedModuleResolver::new(compiler::StaticModules(SHIPPED_MODULES))
}

/// Each module of the shipped library: its name, its dimension, its text. Every file is listed
/// (`every_shipped_module_is_listed`).
#[cfg(any(test, feature = "test-support"))]
const SHIPPED_MODULES: &[(&str, Option<Dimension>, &str)] = &[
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
        Some(Dimension::Two),
        include_str!("../../../../apps/editor/res/Library/Modules/dimension/2d.wgsl"),
    ),
    (
        "coollab::dimension",
        Some(Dimension::Three),
        include_str!("../../../../apps/editor/res/Library/Modules/dimension/3d.wgsl"),
    ),
    (
        "coollab::keyframe_table",
        None,
        include_str!("../../../../apps/editor/res/Library/Modules/keyframe_table.wgsl"),
    ),
    (
        "coollab::extrapolation",
        None,
        include_str!("../../../../apps/editor/res/Library/Modules/extrapolation.wgsl"),
    ),
    (
        "coollab::blend",
        None,
        include_str!("../../../../apps/editor/res/Library/Modules/blend.wgsl"),
    ),
    (
        "coollab::hexagonal_grid",
        None,
        include_str!("../../../../apps/editor/res/Library/Modules/hexagonal_grid.wgsl"),
    ),
    (
        "coollab::star",
        None,
        include_str!("../../../../apps/editor/res/Library/Modules/star.wgsl"),
    ),
    (
        "coollab::shape_edges",
        None,
        include_str!("../../../../apps/editor/res/Library/Modules/shape_edges.wgsl"),
    ),
    (
        "coollab::shapes",
        None,
        include_str!("../../../../apps/editor/res/Library/Modules/shapes.wgsl"),
    ),
];

#[cfg(test)]
mod tests {
    use super::SHIPPED_MODULES;
    use compiler::module_file_dimension;
    use std::path::Path;

    /// A module missing from the list, or listed under another name or dimension than the library
    /// gives its file, would leave the tests app unable to compile a Brick importing it, while the
    /// editor reads it fine.
    #[test]
    fn every_shipped_module_is_listed() {
        let folder =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/editor/res/Library/Modules");
        let mut unlisted = Vec::new();
        for file in walkdir::WalkDir::new(&folder) {
            let path = file.unwrap().into_path();
            if path.extension().is_none_or(|extension| extension != "wgsl") {
                continue;
            }
            // Named as the library names it: `coollab::` and its folders under `Modules/`, then
            // its file's name, but for a file of a module written once per dimension, which its
            // folder names.
            let stem = path.file_stem().unwrap().to_str().unwrap();
            let dimension = module_file_dimension(stem);
            let folders = path.parent().unwrap().strip_prefix(&folder).unwrap();
            let mut segments = vec!["coollab"];
            segments.extend(folders.iter().map(|folder| folder.to_str().unwrap()));
            if dimension.is_none() {
                segments.push(stem);
            }
            let name = segments.join("::");
            let text = std::fs::read_to_string(&path).unwrap();
            let expected = (name.as_str(), dimension, text.as_str());
            if !SHIPPED_MODULES.contains(&expected) {
                unlisted.push(path);
            }
        }
        assert!(
            unlisted.is_empty(),
            "list them in `SHIPPED_MODULES`, named after their path: {unlisted:?}"
        );
    }
}
