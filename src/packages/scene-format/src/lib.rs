//! The contract every scene format implements, and what the formats, the
//! library and a project share: a scene's id, a file a scene reads
//! ([`FileOnDisk`]), a scene ready to be placed in a graph
//! ([`CallableScene`]), and the scenes a graph is built against
//! ([`CallableScenes`]). A format - an ISF, an image file, Coollab's own graph
//! one day - is the implementation detail behind a scene, which the user never
//! sees: they see a black box with inputs and outputs.
//!
//! A format's source knows the files it reads, located as its holder locates
//! them - a type parameter `Location`: [`FileOnDisk`] for a library and for
//! compiling, an asset of the project for a project's copy
//! (`208-Project Assets.md`). Each source changes how its files are located
//! with its own `try_map_files`.
//!
//! A format gives a scene's signature, cheaply, and compiles the scene to a
//! `Module` of its own, which a graph placing it calls
//! (`compiler::ir::DtnCall`): a scene compiles once however many times it is
//! placed. See `214-Scene Formats.md` and `224-Scenes as Called Functions.md`.

mod callable;
mod scene_id;

pub use callable::{CallableScene, CallableScenes};
pub use scene_id::SceneId;

use compiler::Signature;
use runtime::operations::Module;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result};

/// How a scene of one format is recognized, read and compiled. Implemented by the
/// format's source, located on disk: what a library reads and what compiling
/// is handed.
///
/// A source names the files it reads by name, each located as its holder
/// locates it - the library at the file beside the scene's, a project at its
/// asset - so a scene never depends on where it came from
/// (`208-Project Assets.md`).
pub trait SceneFormat:
    Sized + Clone + std::fmt::Debug + std::hash::Hash + Eq + Serialize + DeserializeOwned
{
    /// Whether `path` is a file of this format, by its name.
    fn recognizes(path: &Path) -> bool;

    /// The file at `path`, with the files it reads found beside it and
    /// hashed.
    fn read(path: &Path) -> Result<Self>;

    /// The pins of `self`, named `name`: cheap - an ISF parses its header, no
    /// code. Also what loaded differently from what the source asked for, for
    /// the app to show.
    fn signature(&self, name: &str) -> Result<(Signature, Vec<Error>)>;

    /// `self`, named `name`, compiled to a module of its own whose entry
    /// takes and returns what [`Self::signature`] says: slow, never on the UI
    /// thread.
    fn compile(&self, name: &str) -> Result<Module>;
}

/// A file a scene reads, where its holder found it: where it is, and what it
/// holds when the holder knows. The hash goes into the op reading the file,
/// so the file is read again exactly when it changes, and read once for every
/// simulation and project reading the same bytes at the same path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FileOnDisk {
    /// Relative to where the runtime reads files from, or absolute.
    pub path: PathBuf,
    /// Of its bytes. Always known for a file a library read; `None` for a file
    /// that can change under its holder, a linked asset: read again by every
    /// new instance of the graph instead.
    #[serde(with = "utils::optional_hash_as_string")]
    #[schemars(with = "Option<String>")]
    pub content_hash: Option<u64>,
}

impl FileOnDisk {
    /// The file at `path`, its bytes hashed.
    pub fn hashed(path: PathBuf) -> Result<Self> {
        let content_hash = utils::hash_file(&path)?
            .with_context(|| format!("the file '{}' is not there", path.display()))?;
        Ok(Self {
            path,
            content_hash: Some(content_hash),
        })
    }
}

/// Of a scene's source, its files located by their hashes rather than by
/// where they are - so a change to the source or to the bytes of a file it
/// reads is a change to the scene, and moving the files is not: what tells a
/// version from another. Stable across runs and machines.
pub fn content_hash(source_with_file_hashes: &impl Serialize) -> u64 {
    // A serialization is deterministic for a given type, which is all a hash
    // compared within one version of Coollab needs.
    utils::stable_hash(&serde_json::to_string(source_with_file_hashes).unwrap_or_default())
}
