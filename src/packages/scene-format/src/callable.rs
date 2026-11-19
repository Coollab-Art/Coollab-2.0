use crate::{SceneFormat, SceneId};
use compiler::Callee;
use compiler::data_graph::ErasedDataNode;
use compiler::ir::DtnCall;
use runtime::operations::UpdateRate;
use slots::Interface;
use std::collections::BTreeMap;
use std::sync::Arc;
use utils::{Error, OptionExt, Result};

/// A scene ready to be placed in a graph: its interface, and its [`Callee`],
/// compiled once, in a task of its own, by the first compile of a graph
/// placing it, and shared by every placement and every compile while it
/// lives. A clone shares the interface and the compile.
///
/// The compile depends only on what the scene was made from, so its result,
/// an error included, is cached with it: its holder makes a new one when that
/// changes ([`Self::source_hash`]).
#[derive(Debug, Clone)]
pub struct CallableScene {
    id: SceneId,
    name: String,
    /// An error when the scene does not load: shown on the UiNodes placing it.
    interface: Result<Arc<Interface>>,
    /// What its interface loaded differently from what its source asked for
    /// (an ISF of an unsupported version read as V2).
    interface_warnings: Vec<Error>,
    source_hash: u64,
    /// Keyed by the scene's id and source hash, so two scenes of the same
    /// content share one compile in flight. See
    /// `230-Scene Compiles as Tasks.md`.
    callee: Callee,
}

impl CallableScene {
    /// The scene `id` of `source`, named `name`, which also labels what it
    /// compiles to: its interface read now (a GLSL scene's
    /// parses its code, to find the builtins it reads), its compile left for
    /// the first compile of a graph placing it.
    pub fn from_source<S: SceneFormat + Send + Sync + 'static>(
        id: SceneId,
        name: impl Into<String>,
        source_hash: u64,
        source: S,
    ) -> Self {
        let name = name.into();
        let (interface, interface_warnings) = match source.interface() {
            Ok((interface, warnings)) => (Ok(Arc::new(interface)), warnings),
            Err(error) => (Err(error), Vec::new()),
        };
        let scene_name: Arc<str> = name.as_str().into();
        let source = Arc::new(source);
        let callee = Callee::new(
            format!("the scene '{name}'"),
            Some(compile_key(id, source_hash)),
            move |task| {
                let (source, scene_name) = (source.clone(), scene_name.clone());
                Box::pin(async move {
                    let (graph, warnings) = source.build_graph(&scene_name, task).await?;
                    let graph: Box<dyn ErasedDataNode> = Box::new(graph);
                    Ok((graph, warnings))
                })
            },
        );
        Self {
            id,
            name,
            interface,
            interface_warnings,
            source_hash,
            callee,
        }
    }

    /// A scene that does not load, for `error`: what a holder keeps for a
    /// scene it could not even make a source of, to show on its UiNodes.
    pub fn unloadable(
        id: SceneId,
        name: impl Into<String>,
        source_hash: u64,
        error: Error,
    ) -> Self {
        let name = name.into();
        let compile_error = error.clone();
        let callee = Callee::new(
            format!("the scene '{name}'"),
            Some(compile_key(id, source_hash)),
            move |_| {
                let compile_error = compile_error.clone();
                Box::pin(async move { Err(compile_error) })
            },
        );
        Self {
            id,
            name,
            interface: Err(error),
            interface_warnings: Vec::new(),
            source_hash,
            callee,
        }
    }

    pub fn id(&self) -> SceneId {
        self.id
    }

    /// What the UiNodes placing it are called.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// A hash of what it was derived from, as its holder hashes it: the
    /// holder makes it again when that moves. Compared within a session only.
    pub fn source_hash(&self) -> u64 {
        self.source_hash
    }

    /// Its interface, or why it does not load.
    pub fn interface(&self) -> Result<&Arc<Interface>> {
        self.interface.as_ref().map_err(Error::clone)
    }

    /// Its compile, which every UiNode placing it shares.
    pub fn callee(&self) -> &Callee {
        &self.callee
    }

    /// A `DtnCall` placing it, labelled `label`: it compiles with the graph
    /// holding the call. Also what its interface loaded differently from
    /// what its source asked for, for the app to show on the UiNode; what it
    /// compiled degraded comes from the compile.
    pub fn place(
        &self,
        label: impl Into<String>,
        update_rate: UpdateRate,
    ) -> Result<(DtnCall, Vec<Error>)> {
        let call = DtnCall::new(label, self.interface()?, self.callee.clone(), update_rate);
        Ok((call, self.interface_warnings.clone()))
    }
}

/// What a scene's compile is shared under: its content.
fn compile_key(id: SceneId, source_hash: u64) -> String {
    format!("compile_scene/{id}/{source_hash}")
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

    /// The scene `id`, which a UiNode of the project places.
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

    /// The interface of the scene `id`; `None` when the project lacks it, or it
    /// does not load.
    pub fn interface(&self, id: SceneId) -> Option<&Arc<Interface>> {
        self.scenes.get(&id)?.interface.as_ref().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::data_graph::DataGraph;
    use compiler::ir::DtnConstant;
    use serde::{Deserialize, Serialize};
    use slots::prelude::NumberValue;
    use slots::{OutputSlot, OutputSlotContract, Produces, SimpleType, SlotId, TypeKind};
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tasks::{Config, TaskContext, Tasks};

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

        fn interface(&self) -> Result<(Interface, Vec<Error>)> {
            let interface = Interface {
                inputs: Vec::new(),
                outputs: vec![OutputSlot::new(OutputSlotContract::new(
                    SlotId::new("value").unwrap(),
                    SimpleType::single(TypeKind::Number),
                    Produces::AtRuntime,
                ))],
            };
            Ok((interface, Vec::new()))
        }

        async fn build_graph(&self, _: &str, _: &TaskContext) -> Result<(DataGraph, Vec<Error>)> {
            self.compiles.fetch_add(1, Ordering::Relaxed);
            let mut graph = DataGraph::new();
            let constant = graph.add_node(DtnConstant::new(NumberValue(1.0)));
            graph.set_output(constant);
            Ok((graph, Vec::new()))
        }
    }

    const ID: SceneId = SceneId::from_raw(1);

    /// One worker, busy with the task compiling a graph placing both:
    /// neither scene's compile can start, let alone end, before both are
    /// asked for.
    fn compile_both_at_once(first: &CallableScene, second: &CallableScene) {
        let tasks = Tasks::new(Config {
            cpu_workers: 1,
            blocking_workers: 0,
            worker_stack_size: None,
        })
        .unwrap();
        let mut graph = DataGraph::new();
        let first = graph.add_node(first.place("first", UpdateRate::EveryFrame).unwrap().0);
        graph.add_node(second.place("second", UpdateRate::EveryFrame).unwrap().0);
        graph.set_output(first.output_pin().unwrap());
        tasks
            .run_and_wait("build", move |task| async move {
                compiler::compile_root(Box::new(graph), &task).await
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
        assert!(first.callee().compiled().is_ok());
        assert!(second.callee().compiled().is_ok());
    }

    #[test]
    fn a_scene_whose_source_moved_compiles_on_its_own() {
        let source = Counted::default();
        let before = CallableScene::from_source(ID, "a", 7, source.clone());
        let after = CallableScene::from_source(ID, "a", 8, source.clone());
        compile_both_at_once(&before, &after);
        assert_eq!(source.compiles.load(Ordering::Relaxed), 2);
    }
}
