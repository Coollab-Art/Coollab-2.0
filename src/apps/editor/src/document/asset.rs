use super::copy::optional_hash_as_string;
use super::{AssetId, Origin};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The folder of a project that holds the files it stores, each named after
/// its asset's id.
pub const ASSETS_FOLDER: &str = "assets";

/// A file the project stores or links, used by its scenes and never placed
/// itself. See `208-Project Assets.md`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Asset {
    pub file: AssetFile,
    /// The file it was copied from, what an update reads again. `None` once
    /// moved in, or for a link.
    pub origin: Option<PathBuf>,
    /// Of the bytes a stored file holds: what tells an asset it can share, and
    /// a file that is not the one the project expects. `None` for a link,
    /// which changes under the project.
    #[serde(with = "optional_hash_as_string")]
    #[schemars(with = "Option<String>")]
    pub content_hash: Option<u64>,
    /// Bumped every time its file changes: what makes the nodes using it read
    /// it again.
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AssetFile {
    /// In the project's [`ASSETS_FOLDER`], named after its id.
    Stored { extension: String },
    /// Left where it was: relative to the project's folder, which is what
    /// travels with a shared folder, and absolute for when that doesn't
    /// resolve.
    // TODO(Assets) fall back to `absolute`, and tell the user, when `relative`
    // resolves nowhere (`208-Project Assets.md`).
    Linked {
        relative: PathBuf,
        absolute: PathBuf,
    },
}

impl Asset {
    /// Where its file is, relative to the project's folder: what the runtime
    /// reads.
    pub fn path(&self, id: AssetId) -> PathBuf {
        match &self.file {
            AssetFile::Stored { extension } => {
                Path::new(ASSETS_FOLDER).join(format!("{id}.{extension}"))
            }
            AssetFile::Linked { relative, .. } => relative.clone(),
        }
    }
}

/// A scene showing an image file: no input, the image as its output.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ImageScene {
    pub name: String,
    pub asset: AssetId,
    /// The library entry it was placed from; `None` for an image the user
    /// imported, whose asset knows the file it came from.
    pub origin: Option<Origin>,
}
