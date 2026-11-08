//! The contract every scene format implements ([`SceneFormat`]), and what the
//! formats, the library and a project share: a scene's id, a file a scene
//! reads ([`FileOnDisk`]), and a scene ready to be placed in a graph
//! ([`CallableScene`]), compiled once to a `Module` of its own that every
//! placement calls. A format - an ISF, an image file, Coollab's own graph one
//! day - is the implementation detail behind a scene, which the user sees as
//! a black box with inputs and outputs. See `214-Scene Formats.md` and
//! `224-Scenes as Called Functions.md`.

mod callable;
mod scene_id;

pub use callable::{CallableScene, CallableScenes};
pub use scene_id::SceneId;

use compiler::Signature;
use runtime::operations::Module;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, ResultExt};

/// Implemented by a format's source type: a value holding one scene of the
/// format, its files located on disk - what a library reads and what
/// compiling is handed. [`Self::recognizes`] and [`Self::read`] are the
/// format-level half, about files of the format; [`Self::signature`] and
/// [`Self::compile`] are about the scene a value holds.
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

    /// The pins of `self`: cheap - an ISF parses its header, no code. Also
    /// what loaded differently from what the source asked for, for the app
    /// to show.
    ///
    /// `id_scope` scopes the ids of the variables the scene's function
    /// declares (an ISF's `TIME`): two scenes compiled with the same one
    /// share them. Not its states' (a `PERSISTENT` buffer), which only have
    /// to be unique within the function, each call keeping its own.
    fn signature(&self, id_scope: &str) -> Result<(Signature, Vec<Error>)>;

    /// `self` compiled to a module of its own whose entry takes and returns
    /// what [`Self::signature`] says, the ids it declares scoped by
    /// `id_scope`: slow, never on the UI thread.
    fn compile(&self, id_scope: &str) -> Result<Module>;
}

/// A file a scene reads, where its holder found it: where it is, and what it
/// holds when the holder knows. The hash goes into the op reading the file,
/// so the file is read again exactly when it changes, and read once for every
/// simulation and project reading the same bytes at the same path.
///
/// A source is generic over how its files are located, a type parameter
/// `Location`: this for a library and for compiling, an asset of the project
/// for a project's copy (`208-Project Assets.md`). Each source changes how
/// its files are located with its own `try_map_files`.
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
pub fn stable_source_hash(source_with_file_hashes: &impl Serialize) -> Result<u64> {
    // A serialization is deterministic for a given type, which is all a hash
    // compared within one version of Coollab needs.
    let serialized = serde_json::to_string(source_with_file_hashes)
        .internal_context("could not serialize a scene's source to hash it")?;
    Ok(utils::stable_hash(&serialized))
}
