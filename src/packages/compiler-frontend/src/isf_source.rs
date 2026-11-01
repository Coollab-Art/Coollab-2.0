//! An ISF with everything it reads: what a library finds next to the file, and
//! what a project copies of it so it never depends on where the library is
//! (`208-Project Assets.md`).

use compiler::isf::IsfFiles;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use utils::{OptionExt, Result, ResultExt};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct IsfSource {
    pub text: String,
    pub vertex_shader: Option<String>,
    /// By `PATH`, as the ISF writes it.
    pub imported: BTreeMap<String, ImportedFile>,
}

/// A file a scene reads: an image an ISF IMPORTs, an image file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ImportedFile {
    /// Where it loads from: relative to where the runtime reads files from,
    /// or absolute.
    pub path: PathBuf,
    /// Of its bytes: what tells a changed image, and two ISFs importing the
    /// same one, apart without reading it again.
    #[serde(with = "utils::hash_as_string")]
    #[schemars(with = "String")]
    pub content_hash: u64,
}

/// Whether the file at `path` is an ISF, by its extension.
pub fn is_isf_file(path: &Path) -> bool {
    utils::extension_lowercase(path).as_deref() == Some("fs")
}

impl IsfSource {
    /// The ISF `text`, named `name`, with the files next to it in `folder`
    /// it reads - the images read once, to hash them.
    // TODO(Web) a browser build gets an ISF's images from wherever it gets the
    // library from, not from disk.
    pub fn read_beside(folder: &Path, name: &str, text: &str) -> Result<Self> {
        let files = IsfFiles::read_beside(folder, name, text)?;
        let imported = files
            .imported
            .into_iter()
            .map(|(name, path)| {
                let content_hash = utils::hash_file(&path)?.with_context(|| {
                    format!("the IMPORTED image '{}' is not there", path.display())
                })?;
                Ok((name, ImportedFile { path, content_hash }))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            text: text.to_owned(),
            vertex_shader: files.vertex_shader,
            imported,
        })
    }

    /// The ISF file at `path`, with the files next to it it reads.
    // TODO(Web) a file the user picked reaches a browser build as bytes, not
    // a path.
    #[allow(clippy::disallowed_methods)]
    pub fn read_file(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read '{}'", path.display()))?;
        let name = path
            .file_name()
            .with_internal_context(|| format!("'{}' has no name", path.display()))?
            .to_string_lossy();
        let folder = path
            .parent()
            .with_internal_context(|| format!("'{}' is in no folder", path.display()))?;
        Self::read_beside(folder, &name, &text)
    }

    /// Of everything it reads, so editing its vertex shader or one of its
    /// images is a change too. One reading no file hashes as its text alone.
    pub fn content_hash(&self) -> u64 {
        if self.vertex_shader.is_none() && self.imported.is_empty() {
            return utils::stable_hash(&self.text);
        }
        let mut hashes = vec![utils::stable_hash(&self.text).to_string()];
        if let Some(vertex_shader) = &self.vertex_shader {
            hashes.push(format!("vs={}", utils::stable_hash(vertex_shader)));
        }
        for (name, file) in &self.imported {
            hashes.push(format!("{name}={}", file.content_hash));
        }
        utils::stable_hash(&hashes.join("\n"))
    }

    /// What the compiler reads.
    pub fn files(&self) -> IsfFiles {
        IsfFiles {
            vertex_shader: self.vertex_shader.clone(),
            imported: self
                .imported
                .iter()
                .map(|(name, file)| (name.clone(), file.path.clone()))
                .collect(),
        }
    }
}
