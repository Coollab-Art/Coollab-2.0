use crate::{SceneFormat, SceneId};
use compiler::Signature;
use compiler::ir::DtnCall;
use runtime::operations::Module;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use utils::{Error, OptionExt, Result};

/// A scene ready to be placed in a graph: its pins, and its module, compiled
/// on first use and shared by every placement and every build of a graph
/// while it lives. Compiled on whatever thread first asks for it - the
/// compile worker, never the UI thread, since compiling is slow (an ISF's
/// GLSL, naga). A clone shares the compiled module.
///
/// The compile depends only on what the scene was made from, so its result,
/// an error included, is cached with it: its holder makes a new one when that
/// changes (`source_hash`).
#[derive(Clone)]
pub struct CallableScene {
    /// What the nodes placing it are called.
    pub name: String,
    /// An error when the scene does not load: shown on the nodes placing it.
    signature: Result<Signature>,
    /// Of what it was made from, as its holder hashes it: the holder makes it
    /// again when that moves.
    pub source_hash: u64,
    compile: Arc<dyn Fn() -> Result<Module> + Send + Sync>,
    module: Arc<OnceLock<Result<Arc<Module>>>>,
}

impl CallableScene {
    /// The scene of `source`, named `name`: its signature read now, which is
    /// cheap, its compile left for its first use. Also what loaded
    /// differently than the source asked for, for the app to show.
    pub fn of<S: SceneFormat + Send + Sync + 'static>(
        name: impl Into<String>,
        source_hash: u64,
        source: S,
    ) -> (Self, Vec<Error>) {
        let name = name.into();
        let (signature, warnings) = match source.signature(&name) {
            Ok((signature, warnings)) => (Ok(signature), warnings),
            Err(error) => (Err(error), Vec::new()),
        };
        let compiled_name = name.clone();
        let scene = Self {
            name,
            signature,
            source_hash,
            compile: Arc::new(move || source.compile(&compiled_name)),
            module: Arc::new(OnceLock::new()),
        };
        (scene, warnings)
    }

    /// A scene that does not load, for `error`: what a holder keeps for a
    /// scene it could not even make a source of, to show on its nodes.
    pub fn unloadable(name: impl Into<String>, source_hash: u64, error: Error) -> Self {
        let compile_error = error.clone();
        Self {
            name: name.into(),
            signature: Err(error),
            source_hash,
            compile: Arc::new(move || Err(compile_error.clone())),
            module: Arc::new(OnceLock::new()),
        }
    }

    /// Its pins, or why it does not load.
    pub fn signature(&self) -> Result<&Signature> {
        self.signature.as_ref().map_err(Error::clone)
    }

    /// Its module, compiled by the first call.
    pub fn module(&self) -> Result<Arc<Module>> {
        self.module
            .get_or_init(|| {
                (self.compile)()
                    .map(Arc::new)
                    .map_err(|error| error.context(format!("the scene '{}' does not compile", self.name)))
            })
            .clone()
    }

    /// A node placing it, labelled `label`: compiles it, the first time.
    pub fn call(&self, label: impl Into<String>) -> Result<DtnCall> {
        Ok(DtnCall::new(label, self.signature()?, self.module()?))
    }
}

impl std::fmt::Debug for CallableScene {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CallableScene")
            .field("name", &self.name)
            .field("signature", &self.signature)
            .field("source_hash", &self.source_hash)
            .field("compiled", &self.module.get().is_some())
            .finish()
    }
}

/// The scenes a project's graphs are built against, by the ids they name
/// them by: what a holder derives from its scenes and their files, and hands
/// to whatever builds a graph. A graph names only the scenes of its own
/// project - placing a library scene copies it (`211-Scenes and Library
/// Copies.md`) - so there is one holder, and no lookup to abstract over.
/// Cheap to clone, and a clone shares each scene's compiled module: what a
/// compile worker is handed. See `214-Scene Formats.md`.
#[derive(Debug, Clone, Default)]
pub struct CallableScenes {
    scenes: BTreeMap<SceneId, CallableScene>,
}

impl CallableScenes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, id: SceneId, scene: CallableScene) {
        self.scenes.insert(id, scene);
    }

    pub fn remove(&mut self, id: SceneId) -> Option<CallableScene> {
        self.scenes.remove(&id)
    }

    /// The scene `id`, which a node of the project places.
    pub fn get(&self, id: SceneId) -> Result<&CallableScene> {
        self.scenes
            .get(&id)
            .with_internal_context(|| format!("a node places scene {id}, which the project lacks"))
    }

    pub fn ids(&self) -> impl Iterator<Item = SceneId> + '_ {
        self.scenes.keys().copied()
    }

    /// Every scene's `source_hash`, by id.
    pub fn source_hashes(&self) -> impl Iterator<Item = (SceneId, u64)> + '_ {
        self.scenes
            .iter()
            .map(|(id, scene)| (*id, scene.source_hash))
    }

    /// The name of the scene `id`, as nodes show it.
    pub fn name(&self, id: SceneId) -> &str {
        self.scenes
            .get(&id)
            .map_or("(missing)", |scene| scene.name.as_str())
    }
}
