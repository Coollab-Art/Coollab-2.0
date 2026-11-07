//! An ISF as a scene: what a library entry, a project's copy and an import
//! hold of it, and how a node runs it (`208-Project Assets.md`).

use crate::{DtnIsf, IsfFiles, parse_isf};
use scene_format::{NodeDefinition, Read, ResolvedFile, SceneFormat};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use utils::{Error, OptionExt, Result, ResultExt};

/// An ISF's code: its fragment shader, and the vertex shader found beside it.
/// Its IMPORTED images are files it names by `PATH`, which its holder
/// resolves.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Shader {
    pub fragment: String,
    pub vertex: Option<String>,
}

impl Shader {
    /// The ISF `fragment`, named `name`, with the files found beside it in
    /// `folder` - what reading a file does, for a caller holding the text.
    // TODO(Web) a browser build gets an ISF's images from wherever it gets the
    // library from, not from disk.
    pub fn read_beside(folder: &Path, name: &str, fragment: &str) -> Result<Read<Self>> {
        let files = IsfFiles::read_beside(folder, name, fragment)?;
        Ok(Read {
            content: Shader {
                fragment: fragment.to_owned(),
                vertex: files.vertex_shader,
            },
            files: files
                .imported
                .into_iter()
                .map(|(name, file)| (name, file.path))
                .collect(),
        })
    }
}

impl SceneFormat for Shader {
    fn is_file(path: &Path) -> bool {
        utils::extension_lowercase(path).as_deref() == Some("fs")
    }

    // TODO(Web) a file the user picked reaches a browser build as bytes, not
    // a path.
    #[allow(
        clippy::disallowed_methods,
        reason = "fires in the browser build only, where reading from a path is the TODO(Web) above"
    )]
    fn read(path: &Path) -> Result<Read<Self>> {
        let fragment = std::fs::read_to_string(path)
            .with_context(|| format!("could not read '{}'", path.display()))?;
        let name = path
            .file_name()
            .with_internal_context(|| format!("'{}' has no name", path.display()))?
            .to_string_lossy();
        let folder = path
            .parent()
            .with_internal_context(|| format!("'{}' is in no folder", path.display()))?;
        Self::read_beside(folder, &name, &fragment)
    }

    fn file_names(&self) -> Vec<String> {
        parse_isf(&self.fragment)
            .map(|isf| {
                isf.meta
                    .IMPORTED
                    .iter()
                    .flatten()
                    .map(|(_, image)| image.PATH.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn definition(
        &self,
        name: &str,
        files: &BTreeMap<String, ResolvedFile>,
    ) -> Result<(NodeDefinition, Vec<Error>)> {
        let files = IsfFiles {
            vertex_shader: self.vertex.clone(),
            imported: files.clone(),
        };
        let (prototype, warnings) = DtnIsf::new(&self.fragment, name, files)?;
        Ok((NodeDefinition::new(name, Box::new(prototype)), warnings))
    }
}
