//! The contract every scene format implements ([`SceneFormat`], and
//! [`FileFormat`] for one whose scenes are files), and what the
//! formats, the library and a project share: a scene's id, a file a scene
//! reads ([`FileOnDisk`]), and a scene ready to be placed in a graph
//! ([`Scene`]), compiled once to an `Executable` of its own that every
//! placement calls - once per [`BoundSlots`]: the types its generic inputs
//! are bound to, the scenes picked for its function slots - or, a scene of
//! ValueFunctions, its graph inlined into each graph placing it
//! ([`Linkage`]). A format - an
//! ISF, an image file, a HirNode built in, Coollab's own graph - is
//! the implementation detail behind a scene, which the user sees as a black
//! box with inputs and outputs. A format hands out its scene's graph;
//! compiling it is the compiler's, through `compiler::compile_unit` like
//! every unit. See `214-Scene Formats.md`,
//! `224-Scenes as Called Functions.md` and `308-Called and Inlined Scenes.md`.
//! Every entry also has its declaration ([`EntryDeclaration`]): what its file declares, merged
//! with the `.clbmeta` sidecar beside it - the id and name a library knows it by, and its
//! [`EntryMetadata`], which a project keeps (`288-Entry Metadata.md`).

mod compilable;
mod interface_state;
mod metadata;

pub use compilable::{Scene, SceneHashes, Scenes};
pub use interface_state::InterfaceState;
pub use metadata::{
    EntryDeclaration, EntryMetadata, SIDECAR_EXTENSION, declaration_of_file, entry_of_sidecar,
    read_sidecar_of, sidecar_path_of,
};
/// Defined in `runtime`, whose value store keys by it.
pub use runtime::SceneId;

use compiler::BoundSlots;
use compiler::hir_graph::HirGraph;
use derivative::Derivative;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use slots::{BoundTypes, Interface};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tasks::TaskContext;
use utils::{Error, OptionExt, Result};

/// Implemented by a format's source type: a value holding one scene of the
/// format - what compiling is handed. A format whose scenes are files also
/// implements [`FileFormat`].
///
/// A source names the files it reads by name, each located as its holder
/// locates it - the library at the file beside the scene's, a project at its
/// asset - so a scene never depends on where it came from
/// (`208-Project Assets.md`).
pub trait SceneFormat: Sized + std::fmt::Debug {
    /// What `self` takes and gives: cheap - an ISF parses its header, no code. Also
    /// what loaded differently from what the source asked for, for the app
    /// to show.
    fn interface(&self) -> Result<(Interface, Vec<Error>)>;

    /// Its [`Self::interface`] and its [`Linkage`], from one read of it: what a [`Scene`] is made
    /// of. `scene_name` labels what it builds.
    fn load(&self, scene_name: &str) -> Result<Loaded>;

    /// `self` as a graph of its own, which the compiler compiles to an
    /// executable whose entry takes and returns what [`Self::interface`] says, its
    /// generic slots bound as `bound` says (empty for a scene with none): one
    /// parameter per input, in order (`HirGraph::declare_parameters`), and
    /// a call of each function picked. It
    /// may be slow (an ISF compiles its shaders, to reflect what they bind),
    /// so it runs in `task`, on the Cpu lane, and may split its work into
    /// slices (an ISF's passes). Also what built degraded (an ISF pass
    /// reading a buffer no pass wrote yet), for the app to show.
    ///
    /// `scene_name` labels what it builds (its passes, its loads).
    fn build_graph(
        &self,
        scene_name: &str,
        bound: &BoundSlots,
        task: &TaskContext,
    ) -> impl Future<Output = Result<(HirGraph, Vec<Error>)>> + Send;
}

/// A scene read by its format ([`SceneFormat::load`]).
#[derive(Debug)]
pub struct Loaded {
    pub interface: Interface,
    /// What loaded differently from what the source asked for, for the app to show.
    pub warnings: Vec<Error>,
    pub linkage: Linkage<(), InlinedGraph>,
}

impl Loaded {
    /// A scene called, of the interface and warnings [`SceneFormat::interface`] gives.
    pub fn called((interface, warnings): (Interface, Vec<Error>)) -> Self {
        Self {
            interface,
            warnings,
            linkage: Linkage::Called(()),
        }
    }
}

/// How a scene is linked into the graphs placing it: called, compiled on its own from
/// [`SceneFormat::build_graph`]; or inlined, its graph built for each placement, from what is
/// read when it is loaded, into the graph placing it - a scene of ValueFunctions, which never
/// cross a compilation unit. Decided by its format, for now. A format says which, a [`Scene`]
/// holds the compiles or the builder, and placing one gives the call or the graph. See
/// `308-Called and Inlined Scenes.md`.
// TODO(Functions) decided by the scene's content: inlined where it is a graph of ValueFunctions
// (step 11 of the functions plan).
#[derive(Debug, Clone)]
pub enum Linkage<Call = (), Graph = HirGraph> {
    Called(Call),
    /// Its graph, a HirNode of its own, which expanding the graph placing it flattens into it:
    /// the ValueFunctions at its outputs splice into their consumers.
    Inlined(Graph),
}

/// What builds an inlined scene's graph for one placement, typed as what is wired into its
/// inputs (`slots::Placement::bound_types`): a function lifted into a ValueFunction's input
/// changes what it computes. Cheap: its source is read when the scene is loaded. See
/// `315-Lifting and the Domain Rule.md`.
#[derive(Clone, Derivative)]
#[derivative(Debug)]
pub struct InlinedGraph(#[derivative(Debug = "ignore")] Arc<BuildGraph>);

type BuildGraph = dyn Fn(&BoundTypes, InlinedOutput) -> Result<HirGraph> + Send + Sync;

/// What an inlined scene's graph gives at its output.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InlinedOutput {
    /// What it computes where it is placed.
    Computed,
    /// The function of its role inputs it computes, which a wire reads in place of its value
    /// where `slots::PassedAsFunction::function_read_by` says: its role inputs are that function's
    /// arguments, with no pin, whatever is bound to them.
    FunctionOfRoleInputs,
}

impl InlinedGraph {
    pub fn new(
        build: impl Fn(&BoundTypes, InlinedOutput) -> Result<HirGraph> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(build))
    }

    pub fn build(&self, bound: &BoundTypes, output: InlinedOutput) -> Result<HirGraph> {
        (self.0)(bound, output)
    }
}

/// A format whose entries are files: what a library reads and watches, and a
/// project copies and saves - a scene format's ([`SceneFormat`]), or a
/// rule's, which no scene is. The file-level half: [`Self::extensions`],
/// [`Self::reads`] and [`Self::read`] are about files of the format.
pub trait FileFormat: Sized + Clone + std::hash::Hash + Eq + Serialize + DeserializeOwned {
    /// The extensions of its files, lowercase.
    fn extensions() -> Vec<&'static str>;

    /// The other files one of its files may read, by their extension, and
    /// which of its files read each: what tells a library which of its
    /// entries to read again when such a file changes.
    fn reads() -> Vec<(&'static str, ReadBy)>;

    /// Whether `path` is a file of this format, by its extension.
    fn recognizes(path: &Path) -> bool {
        has_one_of_extensions(path, &Self::extensions())
    }

    /// The file at `path`, with the files it reads found beside it and
    /// hashed.
    fn read(path: &Path) -> Result<Self>;

    /// What the file itself declares of its entry: an ISF's `CATEGORIES`, a
    /// rule's doc. A sidecar adds to it ([`read_sidecar_of`]).
    fn declaration(&self) -> Result<EntryDeclaration>;
}

/// Whether the extension of `path`, lowercased, is one of `extensions`.
pub fn has_one_of_extensions(path: &Path, extensions: &[&str]) -> bool {
    utils::extension_lowercase(path)
        .is_some_and(|extension| extensions.contains(&extension.as_str()))
}

/// Which files of a format read a file of another extension
/// ([`FileFormat::reads`]).
// TODO(Library) an image change reads every ISF of its library again
// (`AnyFileOfItsLibrary`), while a module change reaches only its importers,
// through the library's import index. Recording, as each entry is read, the
// files it reads - an ISF's IMPORTED paths, the `.vs` beside a `.fs`, its
// modules - would let one exact `readers_of(paths)` replace `ReadBy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadBy {
    /// The file of the same name beside it: an ISF's `.vs`.
    TheFileBeside,
    /// Any file of its library, which may name it by a path climbing out of
    /// its own folder: an image an ISF IMPORTs.
    AnyFileOfItsLibrary,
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
    /// Stable across runs and machines (`utils::StableHasher`): two files with
    /// the same bytes share it, whatever their path. Always known for a file a
    /// library read; `None` for a file that can change under its holder, a
    /// linked asset: read again when the app says it changed instead
    /// (`Runtime::files_changed`).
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
