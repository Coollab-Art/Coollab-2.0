use super::AssetId;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use utils::{Result, ResultExt};

/// The folder of a project that holds the files it stores, each named after
/// its asset's id.
pub const ASSETS_FOLDER: &str = "assets";

/// A file the project stores or links, used by its scenes and never placed
/// itself. See `208-Project Assets.md`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Asset {
    pub file: AssetFile,
    /// Where its bytes are copied in from while the project lacks them
    /// (`project::BringInAssetFiles`): the user's file, the library's, the
    /// project it was pasted from. `None` once moved in, or for a link. What
    /// the scene came from - and updates from - is its scene's origin.
    pub copy_from: Option<PathBuf>,
    /// The hash of the bytes a stored file holds, stable across runs and
    /// machines (`utils::StableHasher`): what tells an asset it can share, and
    /// a file that is not the one the project expects. `None` for a link,
    /// which changes under the project.
    #[serde(with = "utils::optional_hash_as_string")]
    #[schemars(with = "Option<String>")]
    pub content_hash: Option<u64>,
    /// Bumped every time its file changes: what makes the UiNodes using it read
    /// it again.
    pub revision: u64,
    /// Who changed its file last ("Jules (laptop)"): what explains a file
    /// that changed under a teammate. `None` for what nobody refreshed.
    #[serde(default)]
    pub refreshed_by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AssetFile {
    /// In the project's [`ASSETS_FOLDER`], named after its id.
    Stored { extension: String },
    /// Authored in the editor - a table's rows - so the document holds its
    /// bytes, as `text`: an edit to it is undone and synced like any other,
    /// and the editor writes it into [`ASSETS_FOLDER`] under its id
    /// (`project::BringInAssetFiles`). It has no content hash, so the runtime
    /// reads its file by version: a change to it reaches what reads it with
    /// no recompile (`246-File Versions.md`).
    Authored { extension: String, text: String },
    /// Left where it was: relative to the project's folder, which is what
    /// travels with a shared folder, and absolute for when that doesn't
    /// resolve - on the machine `linked_on`, which linked it, and copies it
    /// into the project for those who miss it (`208-Project Assets.md`).
    // TODO(Assets) fall back to `absolute`, and tell the user, when `relative`
    // resolves nowhere (`208-Project Assets.md`).
    Linked {
        relative: PathBuf,
        absolute: PathBuf,
        /// The machine's id; `None` for a link of a project from before
        /// machines were recorded.
        #[serde(default)]
        linked_on: Option<String>,
    },
}

impl Asset {
    /// Authored in the editor as `text`, a file of `extension`, by `by`.
    pub fn authored(extension: &str, text: String, by: Option<String>) -> Self {
        Asset {
            file: AssetFile::Authored {
                extension: extension.to_owned(),
                text,
            },
            copy_from: None,
            content_hash: None,
            revision: 0,
            refreshed_by: by,
        }
    }

    /// Where its file is, relative to the project's folder: what the runtime
    /// reads.
    pub fn path(&self, id: AssetId) -> PathBuf {
        match &self.file {
            AssetFile::Stored { extension } | AssetFile::Authored { extension, .. } => {
                Path::new(ASSETS_FOLDER).join(format!("{id}.{extension}"))
            }
            AssetFile::Linked { relative, .. } => relative.clone(),
        }
    }
}

impl AssetFile {
    /// The file at `path` left where it is, linked from the project in
    /// `project_folder` on the machine `machine_id`.
    pub fn linked(path: &Path, project_folder: &Path, machine_id: &str) -> Result<Self> {
        Ok(AssetFile::Linked {
            relative: pathdiff::diff_paths(path, project_folder).unwrap_or_else(|| path.to_owned()),
            absolute: std::path::absolute(path)
                .with_context(|| format!("could not resolve '{}'", path.display()))?,
            linked_on: Some(machine_id.to_owned()),
        })
    }

    /// A file stored in the project, copied from `path`: of the same
    /// extension, lowercased.
    pub fn stored_like(path: &Path) -> Self {
        AssetFile::Stored {
            extension: utils::extension_lowercase(path).unwrap_or_default(),
        }
    }
}
