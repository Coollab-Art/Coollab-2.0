use crate::{InterfaceState, SceneFormat, SceneId};
use compiler::hir_graph::ErasedHirNode;
use compiler::ir::HirCall;
use compiler::ir::UpdateRate;
use compiler::{BoundSlots, Callee, OutputsAs, WeakCallees};
use derivative::Derivative;
use slots::{Interface, LibraryEntryId, ReadAsFunction, SlotId};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;
use utils::{Error, OptionExt, Result, session_hash};

/// A scene ready to be placed in a graph: its interface, and its [`Callee`]s, one per
/// [`BoundSlots`] (the types its generic inputs are bound to, the scenes picked for its function
/// slots, what it is read as at its outputs; one for a scene with none), each compiled once, in a
/// task of its own, by the first compile of a graph placing it so, and shared by every such
/// placement and every compile while it lives - specialized for the code of the functions wired
/// into it by the graph placing it. A clone shares the interface and the compiles.
///
/// A compile depends only on what the scene was made from and what it is
/// bound to, so its result, an error included, is cached with it: its
/// holder makes a new one when the source changes ([`Self::source_hash`]),
/// which keeps the compiles of the one it replaces when what they depend on
/// did not change ([`Scenes::insert_keeping_compiles`]).
#[derive(Clone, Derivative)]
#[derivative(Debug)]
pub struct Scene {
    id: SceneId,
    name: String,
    /// Failed when the scene does not load: shown on the UiNodes placing it.
    interface: InterfaceState,
    /// While pending, the interface it had before: what the UiNodes placing it keep drawing
    /// meanwhile ([`Self::latest_interface`]).
    last_interface: Option<Arc<Interface>>,
    /// What its interface loaded differently from what its source asked for
    /// (an ISF of an unsupported version read as V2).
    interface_warnings: Vec<Error>,
    hashes: SceneHashes,
    callees: Callees,
    /// The scene each library entry its nested placements place resolves to: those its default
    /// functions name - of its function inputs and the functions nested in them
    /// (`slots::DefaultFunction::entries`) - and the scenes its wires' bridges go through
    /// (`slots::BridgeStep::entry`). What its holder resolved them to.
    owned_entry_copies: BTreeMap<LibraryEntryId, SceneId>,
}

/// The compiles of a scene.
#[derive(Clone, Derivative)]
#[derivative(Debug)]
struct Callees {
    /// By what they are compiled for, each made on the first placement
    /// binding it, and held as long as a graph placing it or an executable linking it lives.
    /// Keyed by the scene's id, compile hash and bound slots, so two scenes of the same content
    /// share one compile in flight. See `230-Scene Compiles as Tasks.md`.
    by_bound_slots: Arc<WeakCallees<BoundSlots>>,
    #[derivative(Debug = "ignore")]
    new_callee: Arc<NewCallee>,
}

/// Makes the callee compiling a scene for what a placement binds.
type NewCallee = dyn Fn(&BoundSlots) -> Callee + Send + Sync;

/// What a [`Scene`] is derived from, as its holder hashes it, and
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

impl Scene {
    /// The scene `id` of `source`, named `name`, which also labels what it
    /// compiles to: its interface read now, its graph built and compiled for
    /// the first compile of a graph placing it.
    pub fn from_source<S: SceneFormat + Send + Sync + 'static>(
        id: SceneId,
        name: impl Into<String>,
        hashes: SceneHashes,
        source: S,
    ) -> Self {
        Self::from_shared_source(id, name, hashes, Arc::new(source))
    }

    /// [`Self::from_source`], of a source its holder keeps too.
    pub fn from_shared_source<S: SceneFormat + Send + Sync + 'static>(
        id: SceneId,
        name: impl Into<String>,
        hashes: SceneHashes,
        source: Arc<S>,
    ) -> Self {
        let name = name.into();
        let (interface, warnings) = match source.interface() {
            Ok(interface) => interface,
            Err(error) => {
                return Self {
                    hashes,
                    ..Self::unloadable(id, name, hashes.source, error)
                };
            }
        };
        // A default or an identity outside its input's domain, or an editing spec its
        // ValueType's widget cannot follow, is refused here, whatever the format: the scene does
        // not load.
        let interface = (interface.verify_values().map(|()| Arc::new(interface))).into();
        let callees = Self::new_callees(id, &name, hashes, source);
        Self {
            id,
            name,
            interface,
            last_interface: None,
            interface_warnings: warnings,
            hashes,
            callees,
            owned_entry_copies: BTreeMap::new(),
        }
    }

    /// The compiles of the scene `id` of `source`, named `name`, none made yet.
    fn new_callees<S: SceneFormat + Send + Sync + 'static>(
        id: SceneId,
        name: &str,
        hashes: SceneHashes,
        source: Arc<S>,
    ) -> Callees {
        let scene_name: Arc<str> = name.into();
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
                        let graph: Box<dyn ErasedHirNode> = Box::new(graph);
                        Ok((graph, warnings))
                    })
                },
            )
        };
        Callees {
            by_bound_slots: Arc::default(),
            new_callee: Arc::new(new_callee),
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
        Self::not_loaded(
            id,
            name.into(),
            SceneHashes::of_whole_source(source_hash),
            InterfaceState::Failed(error),
        )
    }

    /// A scene whose holder is still working out its interface (an ISF's, parsed on a task) or
    /// what it is derived from (a particle rule it places, reflected on a task): nothing compiles
    /// it, and the UiNodes placing it keep the pins of `last`, the interface it had before, if
    /// any - its holder derives it again once that lands.
    pub fn pending(
        id: SceneId,
        name: impl Into<String>,
        hashes: SceneHashes,
        last: Option<Arc<Interface>>,
    ) -> Self {
        Self {
            last_interface: last,
            ..Self::not_loaded(id, name.into(), hashes, InterfaceState::Pending)
        }
    }

    /// A scene of no interface, failed or pending, whose compile fails as `interface` says.
    fn not_loaded(
        id: SceneId,
        name: String,
        hashes: SceneHashes,
        interface: InterfaceState,
    ) -> Self {
        let compile_error = match interface.ready_or_error() {
            Ok(_) => {
                utils::internal_error!("the scene '{name}' has an interface, yet is not loaded")
            }
            Err(error) => error,
        };
        let scene_name = name.clone();
        let new_callee = move |bound: &BoundSlots| {
            let compile_error = compile_error.clone();
            Callee::new(
                format!("the scene '{scene_name}'"),
                Some(compile_key(id, hashes.compile, bound)),
                move |_| {
                    let compile_error = compile_error.clone();
                    Box::pin(async move { Err(compile_error) })
                },
            )
        };
        Self {
            id,
            name,
            interface,
            last_interface: None,
            interface_warnings: Vec::new(),
            hashes,
            callees: Callees {
                by_bound_slots: Arc::default(),
                new_callee: Arc::new(new_callee),
            },
            owned_entry_copies: BTreeMap::new(),
        }
    }

    /// The scene, `map` applied to why it does not load and to its interface's warnings: what a
    /// holder knowing better than its format how to fix them says instead.
    pub fn with_errors_mapped(self, map: impl Fn(Error) -> Error) -> Self {
        let interface_warnings = self.interface_warnings.into_iter().map(&map).collect();
        match self.interface {
            // Its callees fail with the error too: made again from the mapped one.
            InterfaceState::Failed(error) => Self {
                last_interface: self.last_interface,
                interface_warnings,
                owned_entry_copies: self.owned_entry_copies,
                ..Self::not_loaded(
                    self.id,
                    self.name,
                    self.hashes,
                    InterfaceState::Failed(map(error)),
                )
            },
            interface => Self {
                interface,
                interface_warnings,
                ..self
            },
        }
    }

    /// It, each library entry its nested placements place resolving to the scene
    /// `owned_entry_copies` gives it: what its holder resolved them to.
    pub fn with_owned_entry_copies(
        mut self,
        owned_entry_copies: BTreeMap<LibraryEntryId, SceneId>,
    ) -> Self {
        self.owned_entry_copies = owned_entry_copies;
        self
    }

    /// The scene its function input `input` places while nothing is wired into it; `None` when
    /// its holder resolved none.
    pub fn default_function(&self, input: &SlotId) -> Option<SceneId> {
        let interface = self.interface.ready()?;
        self.owned_entry_copy(interface.input(input.as_str())?.default_entry()?)
    }

    /// The scene `entry`, which one of its nested placements places, resolves to; `None` when its
    /// holder resolved none.
    pub fn owned_entry_copy(&self, entry: &LibraryEntryId) -> Option<SceneId> {
        self.owned_entry_copies.get(entry).copied()
    }

    /// The scene each library entry its nested placements place resolves to.
    pub fn owned_entry_copies(&self) -> &BTreeMap<LibraryEntryId, SceneId> {
        &self.owned_entry_copies
    }

    pub fn id(&self) -> SceneId {
        self.id
    }

    /// The same scene, identified as `id`: how a scene only its placement holds is placed
    /// ([`crate::InlineSource`]). Its compiles are keyed by its id, so it shares none.
    pub fn with_id(self, id: SceneId) -> Self {
        Self { id, ..self }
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

    /// Its interface, why it does not load, or that its holder is still working it out.
    pub fn interface(&self) -> &InterfaceState {
        &self.interface
    }

    /// Its interface, or while pending the last one it had: what the UiNodes placing it draw, so
    /// their pins do not flicker while it is worked out again (`344-ISF Interface on a Task.md`).
    pub fn latest_interface(&self) -> InterfaceState<&Arc<Interface>, &Error> {
        match (&self.interface, &self.last_interface) {
            (InterfaceState::Pending, Some(last)) => InterfaceState::Ready(last),
            (interface, _) => interface.as_ref(),
        }
    }

    /// Its compile for `bound`, which every UiNode placing it so shares.
    /// Compiled once for as long as something placing or linking it lives: a placement after
    /// the last of them gets a new one, which compiles again (`260-Generic Interfaces.md`).
    pub fn callee_for(&self, bound: &BoundSlots) -> Callee {
        let Callees {
            by_bound_slots,
            new_callee,
        } = &self.callees;
        let Ok(callee) =
            by_bound_slots.get_or_make(bound.clone(), || Ok::<_, Infallible>(new_callee(bound)));
        callee
    }

    /// It placed in a graph, labelled `label`, its generic slots bound as
    /// `bound` says (`Interface::bind`, a scene per function input): a
    /// `HirCall` compiling with the graph holding the call, once for those, stepping its callee
    /// at `update_rate`. Also what its interface loaded
    /// differently from what its source asked for, for the app to show on
    /// the UiNode; what it compiled degraded comes from the compile.
    pub fn place(
        &self,
        label: impl Into<String>,
        bound: &BoundSlots,
        update_rate: UpdateRate,
    ) -> Result<(HirCall, Vec<Error>)> {
        let interface = self.interface.ready_or_error()?;
        let call = HirCall::new(
            label,
            interface,
            &bound.types,
            self.callee_for(bound),
            update_rate,
        )?;
        Ok((call, self.interface_warnings.clone()))
    }

    /// It placed as `function`, the function of some of its inputs its one output computes
    /// (`slots::Interface::read_as_function_by`), labelled `label`, its other inputs bound as
    /// `bound` says ([`OutputsAs::FunctionOf`]): a call taking its other inputs, returning that
    /// function.
    pub fn place_as_function(
        &self,
        label: impl Into<String>,
        bound: &BoundSlots,
        function: &ReadAsFunction,
    ) -> Result<HirCall> {
        let as_function = self.interface.ready_or_error()?.as_function(function);
        let bound = BoundSlots {
            outputs: OutputsAs::FunctionOf(function.arguments.clone()),
            ..bound.clone()
        };
        HirCall::new(
            label,
            &as_function,
            &bound.types,
            self.callee_for(&bound),
            UpdateRate::EveryFrame,
        )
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
/// Cheap to clone, and a clone shares each scene's compiled executable: what a
/// compile task is handed. See `214-Scene Formats.md`.
#[derive(Debug, Clone, Default)]
pub struct Scenes {
    scenes: BTreeMap<SceneId, Scene>,
}

impl Scenes {
    pub fn new() -> Self {
        Self::default()
    }

    /// `scene`, in place of the one of its id, whose compiles it keeps when
    /// they depend on the same ([`Scene::compile_hash`]): an edit
    /// only its interface reads compiles nothing again. A pending scene's compiles are only its
    /// error: never kept.
    pub fn insert_keeping_compiles(&mut self, mut scene: Scene) {
        if let Some(replaced) = self.scenes.get(&scene.id)
            && replaced.compile_hash() == scene.compile_hash()
            && !replaced.interface.is_pending()
        {
            scene.callees.by_bound_slots = replaced.callees.by_bound_slots.clone();
        }
        self.scenes.insert(scene.id, scene);
    }

    pub fn remove(&mut self, id: SceneId) -> Option<Scene> {
        self.scenes.remove(&id)
    }

    /// The scene `id`, which a UiNode of the project places.
    pub fn get(&self, id: SceneId) -> Result<&Scene> {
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

    /// The interface of the scene `id`; `None` when the project lacks it, it
    /// does not load, or it is pending.
    pub fn interface(&self, id: SceneId) -> Option<&Arc<Interface>> {
        self.scenes.get(&id)?.interface.ready()
    }

    /// The interface of the scene `id`, or while it is pending the last one it had
    /// ([`Scene::latest_interface`]); `None` when the project lacks it, it does not load, or it is
    /// pending with none before.
    pub fn latest_interface(&self, id: SceneId) -> Option<&Arc<Interface>> {
        self.scenes.get(&id)?.latest_interface().ready().copied()
    }

    /// Whether one of its scenes is pending (`Scene::pending`): a scene placing it then is too.
    pub fn any_pending(&self) -> bool {
        (self.scenes.values()).any(|scene| scene.interface.is_pending())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::CompileDebugOptions;
    use compiler::hir_graph::HirGraph;
    use compiler::ir::HirConstant;
    use compiler::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
    use compiler::table::{HirKeepFirstRows, HirLoadCsv};
    use runtime::operations::Executable;
    use runtime::operations::prelude::DtyInteger;
    use slots::prelude::{IntegerValue, NumberValue, PathValue};
    use slots::{
        AcceptedEncodings, Arriving, BundleContract, Encoding, InputSlot, InputSlotContract,
        LeafType, Member, OutputSlot, OutputSlotContract, ProducedEncoding, SlotId, SlotType,
        Table, ValueType,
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
                    LeafType::single(ValueType::Number),
                    ProducedEncoding::AtRuntime,
                ))],
            };
            Ok((interface, Vec::new()))
        }

        async fn build_graph(
            &self,
            _: &str,
            bound: &BoundSlots,
            _: &TaskContext,
        ) -> Result<(HirGraph, Vec<Error>)> {
            self.compiles.fetch_add(1, Ordering::Relaxed);
            let mut graph = HirGraph::new();
            if !self.keeps_first_rows {
                let constant = graph.add_node(HirConstant::new(NumberValue(1.0)));
                graph.set_output(constant);
                return Ok((graph, Vec::new()));
            }
            let interface = self.interface()?.0;
            let (parameters, _) = graph.declare_parameters(&interface.inputs, &bound.types)?;
            let [table, count] = &parameters[..] else {
                panic!("the first rows take a Table and a count");
            };
            let Some(bundle) = table.pin_type().as_data_slot().and_then(SlotType::as_table) else {
                panic!("the first rows are bound to a Table");
            };
            let mut kept = HirKeepFirstRows::new(bundle);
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
            LeafType::single(ValueType::Integer),
            AcceptedEncodings::only(Encoding::Integer),
        );
        Interface {
            inputs: vec![InputSlot::new(any_table), InputSlot::new(count)],
            outputs: vec![OutputSlot::new(kept)],
        }
    }

    const ID: SceneId = SceneId::from_raw(1);

    /// One worker, busy with the task compiling a graph placing both:
    /// neither scene's compile can start, let alone end, before both are
    /// asked for. The executable keeps their callees alive.
    fn compile_both_at_once(first: &Scene, second: &Scene) -> Executable {
        let tasks = Tasks::new(Config {
            cpu_workers: 1,
            blocking_workers: 0,
            worker_stack_size: None,
        })
        .unwrap();
        let mut graph = HirGraph::new();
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
        let compiled = tasks
            .run_and_wait("build", move |task| async move {
                compiler::compile_root(Box::new(graph), CompileDebugOptions::current(), &task).await
            })
            .unwrap();
        tasks.shutdown();
        Arc::unwrap_or_clone(compiled.executable)
    }

    #[test]
    fn two_scenes_of_the_same_content_share_one_compile_in_flight() {
        let source = Counted::default();
        let first = Scene::from_source(ID, "a", SceneHashes::of_whole_source(7), source.clone());
        let second = Scene::from_source(ID, "a", SceneHashes::of_whole_source(7), source.clone());
        let _executable = compile_both_at_once(&first, &second);
        assert_eq!(source.compiles.load(Ordering::Relaxed), 1);
        assert!(first.callee_for(&BoundSlots::default()).compiled().is_ok());
        assert!(second.callee_for(&BoundSlots::default()).compiled().is_ok());
    }

    /// A Table of `columns` numbers, loaded from a CSV.
    fn numbers_table(graph: &mut HirGraph, columns: &[&str]) -> OutputPin<TypedAtConstruction> {
        let table = Table::new(
            columns
                .iter()
                .map(|id| Member {
                    id: SlotId::new(*id).unwrap(),
                    slot_type: SlotType::column_of(ValueType::Number),
                    role: None,
                })
                .collect(),
            vec![],
        )
        .unwrap();
        let path = graph.add_node(HirConstant::new(PathValue::new("rows.csv")));
        let mut load = HirLoadCsv::new(table).unwrap();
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
        let scene = Scene::from_source(
            ID,
            "first rows",
            SceneHashes::of_whole_source(7),
            source.clone(),
        );
        let interface = scene.interface().ready().unwrap().clone();
        let mut graph = HirGraph::new();
        let tables = [
            numbers_table(&mut graph, &["x"]),
            numbers_table(&mut graph, &["x"]),
            numbers_table(&mut graph, &["x", "y"]),
        ];
        let mut placed = Vec::new();
        for (index, table) in tables.into_iter().enumerate() {
            let bound = BoundSlots::of_types(
                interface
                    .bind(None, |_| {
                        (table.pin_type().as_data_slot().cloned()).map(Arriving::encoding_unknown)
                    })
                    .unwrap(),
            );
            let (call, _) = scene
                .place(
                    format!("first rows {index}"),
                    &bound,
                    UpdateRate::EveryFrame,
                )
                .unwrap();
            let mut call = call;
            call.input_pin("table").unwrap().connect(table).unwrap();
            let count = graph.add_node(HirConstant::new(IntegerValue(1)));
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
        let _executable = tasks
            .run_and_wait("build", move |task| async move {
                compiler::compile_root(Box::new(graph), CompileDebugOptions::current(), &task).await
            })
            .unwrap();
        tasks.shutdown();
        assert_eq!(source.compiles.load(Ordering::Relaxed), 2);
        for bound in &placed {
            assert!(scene.callee_for(bound).compiled().is_ok());
        }
    }

    /// A scene keeps its callee while something holds it - a graph placing it, an executable
    /// linking it - and compiles anew once the last of them is gone.
    #[test]
    fn a_scene_keeps_a_callee_while_something_holds_it() {
        let source = Counted::default();
        let scene = Scene::from_source(ID, "a", SceneHashes::of_whole_source(7), source.clone());
        let other = Scene::from_source(
            SceneId::from_raw(2),
            "b",
            SceneHashes::of_whole_source(8),
            source.clone(),
        );
        let executable = compile_both_at_once(&scene, &other);
        assert_eq!(source.compiles.load(Ordering::Relaxed), 2);
        let held = scene.callee_for(&BoundSlots::default());
        assert!(held.compiled().is_ok());
        drop((held, executable));
        assert!(scene.callee_for(&BoundSlots::default()).compiled().is_err());
    }

    /// However many types a generic scene is placed on at once, none of its live placements
    /// compiles again at the next build.
    #[test]
    fn a_scene_never_drops_the_callee_of_a_live_placement() {
        let source = Counted {
            keeps_first_rows: true,
            ..Counted::default()
        };
        let scene = Scene::from_source(ID, "first rows", SceneHashes::of_whole_source(7), source);
        let interface = scene.interface().ready().unwrap().clone();
        let callees: Vec<(BoundSlots, Callee)> = (0..20)
            .map(|index| {
                let column = Member {
                    id: SlotId::new(format!("x{index}")).unwrap(),
                    slot_type: SlotType::column_of(ValueType::Number),
                    role: None,
                };
                let table = Table::new(vec![column], vec![]).unwrap().slot_type();
                let bound = BoundSlots::of_types(
                    interface
                        .bind(None, |_| Some(Arriving::encoding_unknown(table.clone())))
                        .unwrap(),
                );
                let callee = scene.callee_for(&bound);
                (bound, callee)
            })
            .collect();
        for (bound, callee) in &callees {
            assert!(scene.callee_for(bound).is_same(callee));
        }
    }

    #[test]
    fn a_scene_whose_source_moved_compiles_on_its_own() {
        let source = Counted::default();
        let before = Scene::from_source(ID, "a", SceneHashes::of_whole_source(7), source.clone());
        let after = Scene::from_source(ID, "a", SceneHashes::of_whole_source(8), source.clone());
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
            Scene::from_source(ID, "a", hashes, source.clone())
        };
        let callee = |scenes: &Scenes| scenes.get(ID).unwrap().callee_for(&BoundSlots::default());
        let mut scenes = Scenes::new();
        scenes.insert_keeping_compiles(derived(1, 1));
        let first = callee(&scenes);
        scenes.insert_keeping_compiles(derived(2, 1));
        assert!(callee(&scenes).is_same(&first));
        scenes.insert_keeping_compiles(derived(3, 2));
        assert!(!callee(&scenes).is_same(&first));
    }
}
