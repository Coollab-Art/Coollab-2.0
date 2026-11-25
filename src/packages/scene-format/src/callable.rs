use crate::{SceneFormat, SceneId};
use compiler::data_graph::ErasedDataNode;
use compiler::ir::DtnCall;
use compiler::ir::UpdateRate;
use compiler::{BoundSlots, Callee};
use derivative::Derivative;
use slots::Interface;
use std::any::Any;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use utils::{Error, OptionExt, Result, session_hash};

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
/// holder makes a new one when the source changes ([`Self::source_hash`]),
/// which keeps the compiles of the one it replaces when what they depend on
/// did not change ([`CallableScenes::insert_keeping_compiles`]).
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
    hashes: SceneHashes,
    /// By what they are compiled for, each made on the first placement
    /// binding it, the least recently placed first. Keyed by the scene's
    /// id, compile hash and bound slots, so two scenes of the same content
    /// share one compile in flight. See `230-Scene Compiles as Tasks.md`.
    callees: Arc<Mutex<Vec<(BoundSlots, Callee)>>>,
    #[derivative(Debug = "ignore")]
    new_callee: Arc<NewCallee>,
    /// The format object it was made from, for a format inlining another's content rather than
    /// calling it ([`Self::downcast_format`]); `None` for a scene that does not load.
    #[derivative(Debug = "ignore")]
    format_object: Option<Arc<dyn Any + Send + Sync>>,
}

/// How many callees a scene keeps, the least recently placed dropped first:
/// a generic scene would otherwise keep a compile for every type it was ever
/// bound to (`CallableScene::callee_for`).
const KEPT_CALLEES: usize = 16;

/// Makes the callee compiling a scene for what a placement binds.
type NewCallee = dyn Fn(&BoundSlots) -> Callee + Send + Sync;

/// What a [`CallableScene`] is derived from, as its holder hashes it, and
/// the part of that its compile depends on: less for an authored scene, whose
/// editing specs and Input defaults only its interface reads. Compared
/// within a session only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneHashes {
    /// What its holder makes it again from when that moves.
    pub source: u64,
    /// What keys its compile.
    pub compile: u64,
}

impl SceneHashes {
    /// For a scene whose compile depends on all it is derived from.
    pub fn of_whole_source(hash: u64) -> Self {
        Self {
            source: hash,
            compile: hash,
        }
    }
}

impl CallableScene {
    /// The scene `id` of `source`, named `name`, which also labels what it
    /// compiles to: its interface read now (a GLSL scene's
    /// parses its code, to find the builtins it reads), its compile left for
    /// the first compile of a graph placing it.
    pub fn from_source<S: SceneFormat + Send + Sync + 'static>(
        id: SceneId,
        name: impl Into<String>,
        hashes: SceneHashes,
        source: S,
    ) -> Self {
        let name = name.into();
        let (interface, interface_warnings) = match source.interface() {
            Ok((interface, warnings)) => (Ok(Arc::new(interface)), warnings),
            Err(error) => (Err(error), Vec::new()),
        };
        let scene_name: Arc<str> = name.as_str().into();
        let source = Arc::new(source);
        let format_object: Arc<dyn Any + Send + Sync> = source.clone();
        let new_callee = move |bound: &BoundSlots| {
            let (source, scene_name) = (source.clone(), scene_name.clone());
            let key = compile_key(id, hashes.compile, bound);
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
            hashes,
            callees: Arc::default(),
            new_callee: Arc::new(new_callee),
            format_object: Some(format_object),
        }
    }

    /// A scene that does not load, for `error`: what a holder keeps for a
    /// scene it could not even make a source of, to show on its UiNodes. Its
    /// compile, the error, depends on all of `source_hash`.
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
            hashes: SceneHashes::of_whole_source(source_hash),
            callees: Arc::default(),
            new_callee: Arc::new(new_callee),
            format_object: None,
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
        self.hashes.source
    }

    /// A hash of what its compile depends on, within what it was derived
    /// from: unchanged by an edit that only its interface reads.
    pub fn compile_hash(&self) -> u64 {
        self.hashes.compile
    }

    /// The format object it was made from, when it is of the format `S`: for a format inlining a
    /// scene placed in its own rather than calling it; `None` for a scene of another format, or
    /// one that does not load.
    pub fn downcast_format<S: SceneFormat + Send + Sync + 'static>(&self) -> Option<&S> {
        self.format_object.as_deref()?.downcast_ref()
    }

    /// Its interface, or why it does not load.
    pub fn interface(&self) -> Result<&Arc<Interface>> {
        self.interface.as_ref().map_err(Error::clone)
    }

    /// Its compile for `bound`, which every UiNode placing it so shares.
    /// It keeps those of its [`KEPT_CALLEES`] latest placements only: a
    /// placement whose callee it dropped gets a new one, which compiles
    /// again (`260-Generic Interfaces.md`).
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

/// What a scene's compile is shared under: what it depends on of its
/// content (`SceneHashes::compile`), and what it is compiled for -
/// the types it is bound to, and the compile of each function picked for
/// it. Within a session only: the hash of what is
/// bound is a `session_hash`.
fn compile_key(id: SceneId, compile_hash: u64, bound: &BoundSlots) -> String {
    if bound.is_empty() {
        return format!("compile_scene/{id}/{compile_hash}");
    }
    format!(
        "compile_scene/{id}/{compile_hash}/{:x}",
        session_hash(bound)
    )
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

    /// `scene`, in place of the one of its id, whose compiles it keeps when
    /// they depend on the same ([`CallableScene::compile_hash`]): an edit
    /// only its interface reads compiles nothing again.
    pub fn insert_keeping_compiles(&mut self, mut scene: CallableScene) {
        if let Some(replaced) = self.scenes.get(&scene.id)
            && replaced.compile_hash() == scene.compile_hash()
        {
            scene.callees = replaced.callees.clone();
        }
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

    /// Only the scenes of `ids` it holds.
    pub fn subset(&self, ids: impl IntoIterator<Item = SceneId>) -> Self {
        let scenes = ids
            .into_iter()
            .filter_map(|id| Some((id, self.scenes.get(&id)?.clone())))
            .collect();
        Self { scenes }
    }

    pub fn ids(&self) -> impl Iterator<Item = SceneId> + '_ {
        self.scenes.keys().copied()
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
    use compiler::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
    use compiler::table::{DtnKeepFirstRows, DtnLoadCsv};
    use runtime::operations::prelude::DtyInteger;
    use slots::prelude::{IntegerValue, NumberValue, PathValue};
    use slots::{
        Accepts, BundleContract, Encoding, InputSlot, InputSlotContract, IntWidth, Member,
        OutputSlot, OutputSlotContract, Produces, SimpleType, SlotId, SlotType, Table, TypeKind,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tasks::{Config, TaskContext, Tasks};

    /// A format whose compile counts its calls, into a counter every clone
    /// shares: a constant, or the first rows of any Table, generic.
    #[derive(Debug, Clone, Default)]
    struct Counted {
        compiles: Arc<AtomicUsize>,
        keeps_first_rows: bool,
    }

    impl SceneFormat for Counted {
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
        let first =
            CallableScene::from_source(ID, "a", SceneHashes::of_whole_source(7), source.clone());
        let second =
            CallableScene::from_source(ID, "a", SceneHashes::of_whole_source(7), source.clone());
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
        let scene = CallableScene::from_source(
            ID,
            "first rows",
            SceneHashes::of_whole_source(7),
            source.clone(),
        );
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
        let scene =
            CallableScene::from_source(ID, "first rows", SceneHashes::of_whole_source(7), source);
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
        let before =
            CallableScene::from_source(ID, "a", SceneHashes::of_whole_source(7), source.clone());
        let after =
            CallableScene::from_source(ID, "a", SceneHashes::of_whole_source(8), source.clone());
        compile_both_at_once(&before, &after);
        assert_eq!(source.compiles.load(Ordering::Relaxed), 2);
    }

    /// A scene derived again keeps the compiles of the one it replaces while
    /// its compile depends on the same, an edit only its interface reads.
    #[test]
    fn a_scene_derived_again_keeps_its_compiles_while_they_depend_on_the_same() {
        let source = Counted::default();
        let derived = |source_hash, compile_hash| {
            let hashes = SceneHashes {
                source: source_hash,
                compile: compile_hash,
            };
            CallableScene::from_source(ID, "a", hashes, source.clone())
        };
        let callee =
            |scenes: &CallableScenes| scenes.get(ID).unwrap().callee_for(&BoundSlots::default());
        let mut scenes = CallableScenes::new();
        scenes.insert_keeping_compiles(derived(1, 1));
        let first = callee(&scenes);
        scenes.insert_keeping_compiles(derived(2, 1));
        assert!(callee(&scenes).is_same(&first));
        scenes.insert_keeping_compiles(derived(3, 2));
        assert!(!callee(&scenes).is_same(&first));
    }
}
