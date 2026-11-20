use crate::{SceneFormat, SceneId};
use compiler::data_graph::ErasedDataNode;
use compiler::ir::DtnCall;
use compiler::{BoundSlots, Callee};
use derivative::Derivative;
use runtime::operations::UpdateRate;
use slots::Interface;
use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
use utils::{Error, OptionExt, Result};

/// A scene ready to be placed in a graph: its interface, and its
/// [`Callee`]s, one per [`BoundSlots`] - the types its generic inputs are
/// bound to, the scenes picked for its function slots; one for a scene with
/// neither - each compiled once, in a task of its own, by the
/// first compile of a graph placing it so, and shared by every such
/// placement and every compile while it lives. A clone shares the interface
/// and the compiles.
///
/// A compile depends only on what the scene was made from and what it is
/// bound to, so its result, an error included, is cached with it: its
/// holder makes a new one when the source changes ([`Self::source_hash`]).
#[derive(Clone, Derivative)]
#[derivative(Debug)]
pub struct CallableScene {
    id: SceneId,
    name: String,
    /// An error when the scene does not load: shown on the UiNodes placing it.
    interface: Result<Arc<Interface>>,
    /// What its interface loaded differently from what its source asked for
    /// (an ISF of an unsupported version read as V2).
    interface_warnings: Vec<Error>,
    source_hash: u64,
    /// By what they are compiled for, each made on the first placement
    /// binding it, the least recently placed first. Keyed by the scene's
    /// id, source hash and bound slots, so two scenes of the same content
    /// share one compile in flight. See `230-Scene Compiles as Tasks.md`.
    callees: Arc<Mutex<Vec<(BoundSlots, Callee)>>>,
    #[derivative(Debug = "ignore")]
    new_callee: Arc<NewCallee>,
}

/// How many callees a scene keeps, the least recently placed dropped first:
/// a generic scene would otherwise keep a compile for every type it was ever
/// bound to (`CallableScene::callee_for`).
const KEPT_CALLEES: usize = 16;

/// Makes the callee compiling a scene for what a placement binds.
type NewCallee = dyn Fn(&BoundSlots) -> Callee + Send + Sync;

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
        let new_callee = move |bound: &BoundSlots| {
            let (source, scene_name) = (source.clone(), scene_name.clone());
            let key = compile_key(id, source_hash, bound);
            let bound = Arc::new(bound.clone());
            Callee::new(
                format!("the scene '{scene_name}'"),
                Some(key),
                move |task| {
                    let (source, scene_name, bound) =
                        (source.clone(), scene_name.clone(), bound.clone());
                    Box::pin(async move {
                        let (graph, warnings) =
                            source.build_graph(&scene_name, &bound, task).await?;
                        let graph: Box<dyn ErasedDataNode> = Box::new(graph);
                        Ok((graph, warnings))
                    })
                },
            )
        };
        Self {
            id,
            name,
            interface,
            interface_warnings,
            source_hash,
            callees: Arc::default(),
            new_callee: Arc::new(new_callee),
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
        let scene_name = name.clone();
        let new_callee = move |bound: &BoundSlots| {
            let compile_error = compile_error.clone();
            Callee::new(
                format!("the scene '{scene_name}'"),
                Some(compile_key(id, source_hash, bound)),
                move |_| {
                    let compile_error = compile_error.clone();
                    Box::pin(async move { Err(compile_error) })
                },
            )
        };
        Self {
            id,
            name,
            interface: Err(error),
            interface_warnings: Vec::new(),
            source_hash,
            callees: Arc::default(),
            new_callee: Arc::new(new_callee),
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

    /// Its compile for `bound`, which every UiNode placing it so shares.
    /// It keeps those of its [`KEPT_CALLEES`] latest placements only: a
    /// placement whose callee it dropped gets a new one, which compiles
    /// again.
    pub fn callee_for(&self, bound: &BoundSlots) -> Callee {
        let mut callees = utils::lock(&self.callees);
        let callee = match callees.iter().position(|(of, _)| of == bound) {
            Some(index) => callees.remove(index).1,
            None => (self.new_callee)(bound),
        };
        callees.push((bound.clone(), callee.clone()));
        if callees.len() > KEPT_CALLEES {
            callees.remove(0);
        }
        callee
    }

    /// A `DtnCall` placing it, labelled `label`, its generic slots bound as
    /// `bound` says (`Interface::bind`, a scene picked per function slot):
    /// it compiles with the graph holding the call, once for those. Also
    /// what its interface loaded
    /// differently from what its source asked for, for the app to show on
    /// the UiNode; what it compiled degraded comes from the compile.
    pub fn place(
        &self,
        label: impl Into<String>,
        bound: &BoundSlots,
        update_rate: UpdateRate,
    ) -> Result<(DtnCall, Vec<Error>)> {
        let call = DtnCall::new(
            label,
            self.interface()?,
            &bound.types,
            self.callee_for(bound),
            update_rate,
        )?;
        Ok((call, self.interface_warnings.clone()))
    }
}

/// What a scene's compile is shared under: its content, and what it is
/// compiled for - the types it is bound to, and the compile of each
/// function picked for it. Within a session only: the hash of what is
/// bound is `DefaultHasher`'s.
fn compile_key(id: SceneId, source_hash: u64, bound: &BoundSlots) -> String {
    if bound.is_empty() {
        return format!("compile_scene/{id}/{source_hash}");
    }
    let mut hasher = DefaultHasher::new();
    bound.hash(&mut hasher);
    format!("compile_scene/{id}/{source_hash}/{:x}", hasher.finish())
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
    use compiler::data_graph::{DataGraph, DataNode};
    use compiler::ir::DtnConstant;
    use compiler::pin::{OutputPin, TypedAtConstruction};
    use compiler::table::{DtnKeepFirstRows, DtnLoadCsv};
    use runtime::operations::prelude::DtyInteger;
    use serde::{Deserialize, Serialize};
    use slots::prelude::{IntegerValue, NumberValue, PathValue};
    use slots::{
        Accepts, BundleContract, Encoding, InputSlot, InputSlotContract, IntWidth, Member,
        OutputSlot, OutputSlotContract, Produces, SimpleType, SlotId, SlotType, Table, TypeKind,
    };
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tasks::{Config, TaskContext, Tasks};

    /// A format whose compile counts its calls, into a counter every clone
    /// shares: a constant, or the first rows of any Table, generic.
    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    struct Counted {
        #[serde(skip)]
        compiles: Arc<AtomicUsize>,
        keeps_first_rows: bool,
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
            if self.keeps_first_rows {
                return Ok((first_rows_interface(), Vec::new()));
            }
            let interface = Interface {
                inputs: Vec::new(),
                outputs: vec![OutputSlot::new(OutputSlotContract::new(
                    SlotId::new("value").unwrap(),
                    SimpleType::single(TypeKind::Number),
                    Produces::AtRuntime,
                ))],
                functions: Vec::new(),
            };
            Ok((interface, Vec::new()))
        }

        async fn build_graph(
            &self,
            _: &str,
            bound: &BoundSlots,
            _: &TaskContext,
        ) -> Result<(DataGraph, Vec<Error>)> {
            self.compiles.fetch_add(1, Ordering::Relaxed);
            let mut graph = DataGraph::new();
            if !self.keeps_first_rows {
                let constant = graph.add_node(DtnConstant::new(NumberValue(1.0)));
                graph.set_output(constant);
                return Ok((graph, Vec::new()));
            }
            let interface = self.interface()?.0;
            let (parameters, _) = graph.declare_parameters(&interface.inputs, &bound.types)?;
            let [table, count] = &parameters[..] else {
                panic!("the first rows take a Table and a count");
            };
            let Some(bundle) = table.data_type().as_slot().and_then(SlotType::as_table) else {
                panic!("the first rows are bound to a Table");
            };
            let mut kept = DtnKeepFirstRows::new(bundle);
            kept.table.connect(table.clone())?;
            kept.count.connect(count.clone().try_typed::<DtyInteger>()?);
            let kept = graph.add_node(kept);
            graph.set_output(kept);
            Ok((graph, Vec::new()))
        }
    }

    /// Any Table, generic, and how many of its rows to keep; the same Table
    /// out.
    fn first_rows_interface() -> Interface {
        let any_table = InputSlotContract::bundle(
            SlotId::new("table").unwrap(),
            BundleContract::new(Vec::new(), true).unwrap(),
        )
        .generic();
        let kept = OutputSlotContract::same_as(SlotId::new("kept").unwrap(), &any_table);
        let count = InputSlotContract::new(
            SlotId::new("count").unwrap(),
            SimpleType::single(TypeKind::Integer),
            Accepts::only(Encoding::Integer(IntWidth::I64)),
        );
        Interface {
            inputs: vec![InputSlot::new(any_table), InputSlot::new(count)],
            outputs: vec![OutputSlot::new(kept)],
            functions: Vec::new(),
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
        let first = graph.add_node(
            first
                .place("first", &BoundSlots::default(), UpdateRate::EveryFrame)
                .unwrap()
                .0,
        );
        graph.add_node(
            second
                .place("second", &BoundSlots::default(), UpdateRate::EveryFrame)
                .unwrap()
                .0,
        );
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
        assert!(first.callee_for(&BoundSlots::default()).compiled().is_ok());
        assert!(second.callee_for(&BoundSlots::default()).compiled().is_ok());
    }

    /// A Table of `columns` numbers, loaded from a CSV.
    fn numbers_table(graph: &mut DataGraph, columns: &[&str]) -> OutputPin<TypedAtConstruction> {
        let table = Table::new(
            columns
                .iter()
                .map(|id| Member {
                    id: SlotId::new(*id).unwrap(),
                    slot_type: SlotType::column_of(TypeKind::Number),
                    role: None,
                })
                .collect(),
            vec![],
        )
        .unwrap();
        let path = graph.add_node(DtnConstant::new(PathValue::new("rows.csv")));
        let mut load = DtnLoadCsv::new(table).unwrap();
        load.path.connect(path);
        graph.add_node(load)
    }

    /// A generic scene compiles once per set of types it is bound to: placed
    /// on two Tables of one type, then on a third of another, it compiles
    /// twice, the first two placements sharing one callee.
    #[test]
    fn a_generic_scene_compiles_once_per_bound_type() {
        let source = Counted {
            keeps_first_rows: true,
            ..Counted::default()
        };
        let scene = CallableScene::from_source(ID, "first rows", 7, source.clone());
        let interface = scene.interface().unwrap().clone();
        let mut graph = DataGraph::new();
        let tables = [
            numbers_table(&mut graph, &["x"]),
            numbers_table(&mut graph, &["x"]),
            numbers_table(&mut graph, &["x", "y"]),
        ];
        let mut placed = Vec::new();
        for (index, table) in tables.into_iter().enumerate() {
            let bound = BoundSlots::of_types(
                interface
                    .bind(|_| table.data_type().as_slot().cloned())
                    .unwrap(),
            );
            let (mut call, _) = scene
                .place(
                    format!("first rows {index}"),
                    &bound,
                    UpdateRate::EveryFrame,
                )
                .unwrap();
            call.input_pin("table").unwrap().connect(table).unwrap();
            let count = graph.add_node(DtnConstant::new(IntegerValue(1)));
            call.input_pin("count").unwrap().connect(count).unwrap();
            placed.push(bound);
            let call = graph.add_node(call);
            graph.set_output(call.output_pin().unwrap());
        }
        assert!(
            scene
                .callee_for(&placed[0])
                .is_same(&scene.callee_for(&placed[1]))
        );
        assert!(
            !scene
                .callee_for(&placed[0])
                .is_same(&scene.callee_for(&placed[2]))
        );
        let tasks = Tasks::new(Config {
            cpu_workers: 1,
            blocking_workers: 0,
            worker_stack_size: None,
        })
        .unwrap();
        tasks
            .run_and_wait("build", move |task| async move {
                compiler::compile_root(Box::new(graph), &task).await
            })
            .unwrap();
        tasks.shutdown();
        assert_eq!(source.compiles.load(Ordering::Relaxed), 2);
        for bound in &placed {
            assert!(scene.callee_for(bound).compiled().is_ok());
        }
    }

    /// A generic scene placed on more types than it keeps callees for drops
    /// the least recently placed: placing it so again makes a new one.
    #[test]
    fn a_scene_keeps_the_callees_of_its_latest_placements_only() {
        let source = Counted {
            keeps_first_rows: true,
            ..Counted::default()
        };
        let scene = CallableScene::from_source(ID, "first rows", 7, source);
        let interface = scene.interface().unwrap().clone();
        let bound: Vec<BoundSlots> = (0..=KEPT_CALLEES)
            .map(|index| {
                let column = Member {
                    id: SlotId::new(format!("x{index}")).unwrap(),
                    slot_type: SlotType::column_of(TypeKind::Number),
                    role: None,
                };
                let table = Table::new(vec![column], vec![]).unwrap().slot_type();
                BoundSlots::of_types(interface.bind(|_| Some(table.clone())).unwrap())
            })
            .collect();
        let first = scene.callee_for(&bound[0]);
        let latest: Vec<Callee> = bound[1..]
            .iter()
            .map(|bound| scene.callee_for(bound))
            .collect();
        assert!(!scene.callee_for(&bound[0]).is_same(&first));
        let last = bound.last().unwrap();
        assert!(scene.callee_for(last).is_same(latest.last().unwrap()));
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
