use crate::{SceneFormat, SceneId};
use compiler::Signature;
use compiler::ir::DtnCall;
use derivative::Derivative;
use runtime::operations::Module;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted, is_cancelled,
};
use utils::{Error, OptionExt, Result};

/// A scene ready to be placed in a graph: its pins, and its module, compiled
/// once by a [`CompileScene`] task the first build reaching it starts, and
/// shared by every placement and every build of a graph while it lives. A
/// clone shares the signature and the compiled module.
///
/// The compile depends only on what the scene was made from, so its result,
/// an error included, is cached with it: its holder makes a new one when that
/// changes ([`Self::source_hash`]).
#[derive(Clone, Derivative)]
#[derivative(Debug)]
pub struct CallableScene {
    id: SceneId,
    name: String,
    /// An error when the scene does not load: shown on the nodes placing it.
    signature: Result<Arc<Signature>>,
    /// What its signature loaded differently from what its source asked for
    /// (an ISF of an unsupported version read as V2).
    signature_warnings: Vec<Error>,
    source_hash: u64,
    #[derivative(Debug = "ignore")]
    compile: Arc<CompileFn>,
    #[derivative(Debug(format_with = "debug_whether_compiled"))]
    compiled: Arc<OnceLock<Result<Compiled>>>,
}

type CompileFuture<'a> = Pin<Box<dyn Future<Output = Result<(Module, Vec<Error>)>> + Send + 'a>>;
type CompileFn = dyn for<'a> Fn(&'a TaskContext) -> CompileFuture<'a> + Send + Sync;

/// Gives a closure the higher-ranked signature of [`CompileFn`], which
/// inference alone does not.
fn compile_fn(
    compile: impl for<'a> Fn(&'a TaskContext) -> CompileFuture<'a> + Send + Sync + 'static,
) -> Arc<CompileFn> {
    Arc::new(compile)
}

#[derive(Clone)]
struct Compiled {
    module: Arc<Module>,
    /// What compiled degraded (an ISF pass reading a buffer no pass wrote yet).
    warnings: Vec<Error>,
}

impl CallableScene {
    /// The scene `id` of `source`, named `name`, which also scopes the
    /// variable ids it declares: its signature read now, which is cheap, its
    /// compile left for the first build reaching it.
    pub fn from_source<S: SceneFormat + Send + Sync + 'static>(
        id: SceneId,
        name: impl Into<String>,
        source_hash: u64,
        source: S,
    ) -> Self {
        let name = name.into();
        let (signature, signature_warnings) = match source.signature() {
            Ok((signature, warnings)) => (Ok(Arc::new(signature)), warnings),
            Err(error) => (Err(error), Vec::new()),
        };
        let id_scope: Arc<str> = name.as_str().into();
        let source = Arc::new(source);
        Self {
            id,
            name,
            signature,
            signature_warnings,
            source_hash,
            compile: compile_fn(move |task| {
                let source = source.clone();
                let id_scope = id_scope.clone();
                Box::pin(async move { source.compile(&id_scope, task).await })
            }),
            compiled: Arc::new(OnceLock::new()),
        }
    }

    /// A scene that does not load, for `error`: what a holder keeps for a
    /// scene it could not even make a source of, to show on its nodes.
    pub fn unloadable(
        id: SceneId,
        name: impl Into<String>,
        source_hash: u64,
        error: Error,
    ) -> Self {
        let compile_error = error.clone();
        Self {
            id,
            name: name.into(),
            signature: Err(error),
            signature_warnings: Vec::new(),
            source_hash,
            compile: compile_fn(move |_| {
                let compile_error = compile_error.clone();
                Box::pin(async move { Err(compile_error) })
            }),
            compiled: Arc::new(OnceLock::new()),
        }
    }

    pub fn id(&self) -> SceneId {
        self.id
    }

    /// What the nodes placing it are called.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// A hash of what it was derived from, as its holder hashes it: the
    /// holder makes it again when that moves. Compared within a session only.
    pub fn source_hash(&self) -> u64 {
        self.source_hash
    }

    /// Its pins, or why it does not load.
    pub fn signature(&self) -> Result<&Arc<Signature>> {
        self.signature.as_ref().map_err(Error::clone)
    }

    /// Starts compiling it, as a child of `task`, unless it already is: the
    /// future only awaits it, so a build starts every scene it reaches before
    /// awaiting any. Two builds asking for it while it compiles share one
    /// compile. Its error is not this future's but the scene's, cached with
    /// it and read by [`Self::place`]; this one fails only when the compile
    /// could not run to its end - cancelled, or the task system gone.
    pub fn compile(&self, task: &TaskContext) -> impl Future<Output = Result<()>> + Send + 'static {
        let started = self.compiled.get().is_none().then(|| {
            task.spawn(CompileScene {
                scene: self.clone(),
            })
        });
        let cell = self.compiled.clone();
        async move {
            if let Some(handle) = started {
                let compiled = handle?.await?;
                // A compile joined by its key may have filled the cell of
                // another scene of the same content.
                cell.get_or_init(|| compiled);
            }
            Ok(())
        }
    }

    /// Its module, once [`Self::compile`] has compiled it. Codegen checks a
    /// call of it against its signature.
    pub fn module(&self) -> Result<Arc<Module>> {
        Ok(self.compiled()?.module.clone())
    }

    /// A node placing it, labelled `label`, once [`Self::compile`] has
    /// compiled it. Also what loaded or compiled differently from what its
    /// source asked for, for the app to show on the node.
    pub fn place(&self, label: impl Into<String>) -> Result<(DtnCall, Vec<Error>)> {
        let compiled = self.compiled()?;
        let call = DtnCall::new(label, self.signature()?, compiled.module.clone());
        let warnings = self
            .signature_warnings
            .iter()
            .chain(&compiled.warnings)
            .cloned()
            .collect();
        Ok((call, warnings))
    }

    fn compiled(&self) -> Result<&Compiled> {
        self.compiled
            .get()
            .with_internal_context(|| {
                format!("the scene '{}' is placed before it compiled", self.name)
            })?
            .as_ref()
            .map_err(Error::clone)
    }
}

fn debug_whether_compiled(
    compiled: &Arc<OnceLock<Result<Compiled>>>,
    formatter: &mut std::fmt::Formatter<'_>,
) -> std::fmt::Result {
    std::fmt::Debug::fmt(&compiled.get().is_some(), formatter)
}

/// Compiles a scene and fills its cell, so every build after it places the
/// scene at once. Keyed by the scene's content, so two builds asking for it
/// while it compiles share one compile. Goes on when the build that started
/// it is superseded: the next build reads what it fills. See
/// `230-Scene Compiles as Tasks.md`.
struct CompileScene {
    scene: CallableScene,
}

impl std::fmt::Debug for CompileScene {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CompileScene")
            .field("name", &self.scene.name)
            .finish()
    }
}

impl Task for CompileScene {
    /// The compile's own outcome, its error included, as the cell caches it.
    type Output = Result<Compiled>;

    fn name(&self) -> String {
        format!("Compile the scene '{}'", self.scene.name)
    }

    /// The build that starts it waits for it.
    fn family(&self) -> Family {
        Family::Awaited
    }

    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        let key = format!("compile_scene/{}/{}", self.scene.id, self.scene.source_hash);
        Some((TaskKey(key), KeyPolicy::Dedup))
    }

    async fn run(self, task: TaskContext) -> Result<Result<Compiled>> {
        let compiled = match (self.scene.compile)(&task).await {
            Ok((module, warnings)) => Ok(Compiled {
                module: Arc::new(module),
                warnings,
            }),
            // Not the scene's: a later build compiles it again.
            Err(error) if is_cancelled(&error) => return Err(error),
            Err(error) => {
                Err(error.context(format!("the scene '{}' does not compile", self.scene.name)))
            }
        };
        Ok(self.scene.compiled.get_or_init(|| compiled).clone())
    }
}

/// The scenes a project's graphs are built against, by the ids they name
/// them by: what a holder derives from its scenes and their files, and hands
/// to whatever builds a graph. A graph names only the scenes of its own
/// project - placing a library scene copies it
/// (`211-Scenes and Library Copies.md`) - so there is one holder, and no lookup to abstract over.
/// Cheap to clone, and a clone shares each scene's compiled module: what a
/// compile task is handed. See `214-Scene Formats.md`.
#[derive(Debug, Clone, Default)]
pub struct CallableScenes {
    scenes: BTreeMap<SceneId, CallableScene>,
}

impl CallableScenes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, scene: CallableScene) {
        self.scenes.insert(scene.id, scene);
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

    /// The name of the scene `id`; `None` when the project lacks it.
    pub fn name(&self, id: SceneId) -> Option<&str> {
        self.scenes.get(&id).map(|scene| scene.name.as_str())
    }

    /// The pins of the scene `id`; `None` when the project lacks it, or it
    /// does not load.
    pub fn signature(&self, id: SceneId) -> Option<&Arc<Signature>> {
        self.scenes.get(&id)?.signature.as_ref().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::data_graph::DataGraph;
    use compiler::ir::DtnConstant;
    use compiler::pin::OutputPinSpec;
    use runtime::operations::prelude::DataType;
    use serde::{Deserialize, Serialize};
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tasks::{Config, Tasks};
    use values::prelude::FloatValue;

    /// A format whose compile counts its calls, into a counter every clone
    /// shares.
    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    struct Counted {
        #[serde(skip)]
        compiles: Arc<AtomicUsize>,
    }

    impl PartialEq for Counted {
        fn eq(&self, _: &Self) -> bool {
            true
        }
    }

    impl Eq for Counted {}

    impl std::hash::Hash for Counted {
        fn hash<H: std::hash::Hasher>(&self, _: &mut H) {}
    }

    impl SceneFormat for Counted {
        fn recognizes(_: &Path) -> bool {
            false
        }

        fn read(_: &Path) -> Result<Self> {
            Ok(Self::default())
        }

        fn signature(&self) -> Result<(Signature, Vec<Error>)> {
            let signature = Signature {
                inputs: Vec::new(),
                output: OutputPinSpec::new("value", DataType::Float),
            };
            Ok((signature, Vec::new()))
        }

        async fn compile(&self, _: &str, _: &TaskContext) -> Result<(Module, Vec<Error>)> {
            self.compiles.fetch_add(1, Ordering::Relaxed);
            let mut graph = DataGraph::new();
            let constant = graph.add_node(DtnConstant::new(FloatValue(1.0)));
            graph.set_output(constant);
            Ok((compiler::compile(Box::new(graph))?, Vec::new()))
        }
    }

    const ID: SceneId = SceneId::from_raw(1);

    /// One worker, busy with the task compiling both: neither compile can
    /// start, let alone end, before both are asked for.
    fn compile_both_at_once(first: &CallableScene, second: &CallableScene) {
        let tasks = Tasks::new(Config {
            cpu_workers: 1,
            blocking_workers: 0,
            worker_stack_size: None,
        })
        .unwrap();
        let (first, second) = (first.clone(), second.clone());
        tasks
            .run_and_wait("build", move |task| async move {
                let first = first.compile(&task);
                let second = second.compile(&task);
                first.await?;
                second.await
            })
            .unwrap();
        tasks.shutdown();
    }

    #[test]
    fn two_scenes_of_the_same_content_share_one_compile_in_flight() {
        let source = Counted::default();
        let first = CallableScene::from_source(ID, "a", 7, source.clone());
        let second = CallableScene::from_source(ID, "a", 7, source.clone());
        compile_both_at_once(&first, &second);
        assert_eq!(source.compiles.load(Ordering::Relaxed), 1);
        assert!(first.place("first").is_ok());
        assert!(second.place("second").is_ok());
    }

    #[test]
    fn a_scene_whose_source_moved_compiles_on_its_own() {
        let source = Counted::default();
        let before = CallableScene::from_source(ID, "a", 7, source.clone());
        let after = CallableScene::from_source(ID, "a", 8, source.clone());
        compile_both_at_once(&before, &after);
        assert_eq!(source.compiles.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_scene_placed_before_it_compiled_is_an_error() {
        let scene = CallableScene::from_source(ID, "a", 7, Counted::default());
        assert!(scene.place("early").is_err());
    }
}
