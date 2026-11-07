//! The contract every scene format implements, and what the formats, the
//! library and a project share: a scene's id, the node that runs a scene
//! (`NodeDefinition`), and the scenes a graph is compiled against
//! (`ResolvedScenes`). A format - an ISF, an image file, Coollab's own graph
//! one day - is the implementation detail behind a scene, which the user never
//! sees: they see a black box with inputs and outputs.
//!
//! Today a format gives a `DataNode` prototype; compiling a scene to a called
//! function of a `Module` comes with the runtime redesign. See
//! `214-Scene Formats.md`.

mod definition;
mod resolved;
mod scene_id;

pub use definition::NodeDefinition;
pub use resolved::{ResolvedScene, ResolvedScenes};
pub use scene_id::SceneId;

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use utils::{Error, Result};

/// What a scene of one format holds, apart from the files it reads, and how it
/// is read and run. Implemented by the content type itself - the one a project
/// stores and a library copies.
///
/// A format names the files it reads by name and never by where they are: its
/// holder resolves each name to a path - the library to the file beside the
/// scene's, a project to its asset - so a scene never depends on where it came
/// from (`208-Project Assets.md`).
pub trait SceneFormat:
    Sized + Clone + std::fmt::Debug + std::hash::Hash + Eq + Serialize + DeserializeOwned
{
    /// Whether `path` is a file of this format, by its name.
    fn is_file(path: &Path) -> bool;

    /// The file at `path`: what it holds, and where the files it reads are,
    /// found beside it.
    fn read(path: &Path) -> Result<Read<Self>>;

    /// The names of the files `self` reads, for its holder to resolve.
    fn file_names(&self) -> Vec<String>;

    /// The node running `self`, named `name`, reading its files where `files`
    /// says (by the names of [`Self::file_names`]). Also what loaded
    /// differently from what the content asked for, for the app to show.
    fn definition(
        &self,
        name: &str,
        files: &BTreeMap<String, ResolvedFile>,
    ) -> Result<(NodeDefinition, Vec<Error>)>;
}

/// A file a scene reads, as its holder resolved it: where it is, and what it
/// holds when the holder knows. The hash goes into the op reading the file,
/// so the file is read again exactly when it changes, and read once for every
/// simulation and project reading the same bytes at the same path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResolvedFile {
    /// Relative to where the runtime reads files from, or absolute.
    pub path: PathBuf,
    /// Of its bytes. `None` for a file that can change under its holder, a
    /// linked asset: read again by every new instance of the graph instead.
    pub content_hash: Option<u64>,
}

impl ResolvedFile {
    /// Each of `paths`, with no hash: for files whose bytes nobody hashed.
    pub fn unhashed(paths: &BTreeMap<String, PathBuf>) -> BTreeMap<String, Self> {
        paths
            .iter()
            .map(|(name, path)| {
                (
                    name.clone(),
                    Self {
                        path: path.clone(),
                        content_hash: None,
                    },
                )
            })
            .collect()
    }
}

/// A file of a format, read: its content and the files it reads, by name.
pub struct Read<Content> {
    pub content: Content,
    pub files: BTreeMap<String, PathBuf>,
}

/// Of a scene's content and of the files it reads, so a change to any of
/// them is a change to the scene: what tells a version from another. Stable
/// across runs and machines.
pub fn content_hash<'a>(
    content: &impl Serialize,
    file_hashes: impl IntoIterator<Item = (&'a String, u64)>,
) -> u64 {
    // A serialization is deterministic for a given type, which is all a hash
    // compared within one version of Coollab needs.
    let mut text = serde_json::to_string(content).unwrap_or_default();
    for (name, hash) in file_hashes {
        text.push('\n');
        text.push_str(name);
        text.push('=');
        text.push_str(&hash.to_string());
    }
    utils::stable_hash(&text)
}
