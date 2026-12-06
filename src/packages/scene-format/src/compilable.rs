use crate::{InlinedGraph, InlinedOutput, InterfaceState, Linkage, Loaded, SceneFormat, SceneId};
use compiler::hir_graph::{ErasedHirNode, HirGraph};
use compiler::ir::HirCall;
use compiler::ir::UpdateRate;
use compiler::{BoundSlots, Callee, WeakCallee};
use derivative::Derivative;
use slots::{BoundTypes, Interface, SlotId};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use utils::{Error, OptionExt, Result, session_hash, unsupported_error};

/// A scene ready to be placed in a graph: its interface, and how it is linked, as its format
/// decides ([`Linkage`]). Called, through its [`Callee`]s, one per [`BoundSlots`]
/// (the types its generic inputs are bound to, the scenes picked for its function slots; one
/// for a scene with neither), each compiled once, in a task of its own, by the
/// first compile of a graph placing it so, and shared by every such
/// placement and every compile while it lives. Or inlined, its graph built for each placement,
/// into the graph placing it. A clone shares the interface
/// and the compiles.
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
    /// What its interface loaded differently from what its source asked for
    /// (an ISF of an unsupported version read as V2).
    interface_warnings: Vec<Error>,
    hashes: SceneHashes,
    /// Its compiles, or what builds the graph each placement inlines into the graph placing it.
    linkage: Linkage<Callees, InlinedGraph>,
    /// The scene each of its function inputs places while nothing is wired into it, by input:
    /// what its holder resolved the default it names to (`slots::InputSlot::default_function`).
    default_functions: BTreeMap<SlotId, SceneId>,
}

/// The compiles of a scene called.
#[derive(Clone, Derivative)]
#[derivative(Debug)]
struct Callees {
    /// By what they are compiled for, each made on the first placement
    /// binding it, and held as long as a graph placing it or an executable linking it lives.
    /// Keyed by the scene's id, compile hash and bound slots, so two scenes of the same content
    /// share one compile in flight. See `230-Scene Compiles as Tasks.md`.
    compiled: Arc<Mutex<HashMap<BoundSlots, WeakCallee>>>,
    #[derivative(Debug = "ignore")]
    new_callee: Arc<NewCallee>,
}

impl Linkage<HirCall> {
    /// The call placing a scene that is called; an internal error on one that is inlined, for a
    /// caller handling calls only.
    pub fn into_call(self) -> Result<HirCall> {
        match self {
            Linkage::Called(call) => Ok(call),
            Linkage::Inlined(graph) => Err(utils::internal_error!(
                "the scene {:?} is inlined, but is placed as a call",
                graph.label
            )),
        }
    }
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
    /// compiles to: loaded now ([`SceneFormat::load`]: a GLSL scene's
    /// parses its code, to find the builtins it reads), its compile left for
    /// the first compile of a graph placing it - or for a scene inlined, its graph built now.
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
        let Loaded {
            interface,
            warnings,
            linkage,
        } = match source.load(&name) {
            Ok(loaded) => loaded,
            Err(error) => {
                return Self {
                    hashes,
                    ..Self::unloadable(id, name, hashes.source, error)
                };
            }
        };
        // A default or an identity outside its input's domain is refused
        // here, whatever the format: the scene does not load.
        let interface = (interface.verify_values().map(|()| Arc::new(interface))).into();
        let linkage = match linkage {
            Linkage::Called(()) => Self::called(id, &name, hashes, source),
            Linkage::Inlined(graph) => Linkage::Inlined(graph),
        };
        Self {
            id,
            name,
            interface,
            interface_warnings: warnings,
            hashes,
            linkage,
            default_functions: BTreeMap::new(),
        }
    }

    /// The compiles of a scene called, `id` of `source`, named `name`.
    fn called<S: SceneFormat + Send + Sync + 'static>(
        id: SceneId,
        name: &str,
        hashes: SceneHashes,
        source: Arc<S>,
    ) -> Linkage<Callees, InlinedGraph> {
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
        Linkage::Called(Callees {
            compiled: Arc::default(),
            new_callee: Arc::new(new_callee),
        })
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

    /// A scene whose holder is still working out what it is derived from (a particle rule it
    /// places, reflected on a task): no UiNode placing it knows its pins yet, and nothing compiles
    /// it - its holder derives it again once that lands.
    pub fn pending(id: SceneId, name: impl Into<String>, hashes: SceneHashes) -> Self {
        Self::not_loaded(id, name.into(), hashes, InterfaceState::Pending)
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
            interface_warnings: Vec::new(),
            hashes,
            linkage: Linkage::Called(Callees {
                compiled: Arc::default(),
                new_callee: Arc::new(new_callee),
            }),
            default_functions: BTreeMap::new(),
        }
    }

    /// It, each of its function inputs placing the scene `default_functions` gives it while
    /// nothing is wired into it: what its holder resolved their defaults to.
    pub fn resolving_defaults_to(mut self, default_functions: BTreeMap<SlotId, SceneId>) -> Self {
        self.default_functions = default_functions;
        self
    }

    /// The scene its function input `input` places while nothing is wired into it; `None` when
    /// its holder resolved none.
    pub fn default_function(&self, input: &SlotId) -> Option<SceneId> {
        self.default_functions.get(input).copied()
    }

    /// The scenes its function inputs place while nothing is wired into them, by input.
    pub fn default_functions(&self) -> &BTreeMap<SlotId, SceneId> {
        &self.default_functions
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

    /// Its interface, why it does not load, or that its holder is still working it out.
    pub fn interface(&self) -> &InterfaceState {
        &self.interface
    }

    /// Its compile for `bound`, which every UiNode placing it so shares.
    /// Compiled once for as long as something placing or linking it lives: a placement after
    /// the last of them gets a new one, which compiles again (`260-Generic Interfaces.md`). Errs on a scene inlined, which compiles in the graph
    /// placing it only.
    pub fn callee_for(&self, bound: &BoundSlots) -> Result<Callee> {
        let Linkage::Called(Callees {
            compiled: callees,
            new_callee,
        }) = &self.linkage
        else {
            return Err(unsupported_error!(
                "calling the scene '{}', which only a graph placing it compiles",
                self.name
            ));
        };
        let mut callees = utils::lock(callees);
        if let Some(callee) = callees.get(bound).and_then(WeakCallee::upgrade) {
            return Ok(callee);
        }
        callees.retain(|_, callee| callee.upgrade().is_some());
        let callee = new_callee(bound);
        callees.insert(bound.clone(), callee.downgrade());
        Ok(callee)
    }

    /// It placed in a graph, labelled `label`, its generic slots bound as
    /// `bound` says (`Interface::bind`, a scene picked per function slot): a
    /// `HirCall` compiling with the graph holding the call, once for those, stepping its callee
    /// at `update_rate`; or its graph built for those types, inlined, which steps with the graph
    /// placing it.
    /// Also what its interface loaded
    /// differently from what its source asked for, for the app to show on
    /// the UiNode; what it compiled degraded comes from the compile.
    pub fn place(
        &self,
        label: impl Into<String>,
        bound: &BoundSlots,
        update_rate: UpdateRate,
    ) -> Result<(Linkage<HirCall>, Vec<Error>)> {
        let interface = self.interface.ready_or_error()?;
        let placed = match &self.linkage {
            Linkage::Called(_) => Linkage::Called(HirCall::new(
                label,
                interface,
                &bound.types,
                self.callee_for(bound)?,
                update_rate,
            )?),
            Linkage::Inlined(graph) => {
                let mut graph = graph.build(&bound.types, InlinedOutput::Computed)?;
                graph.label = Some(label.into());
                Linkage::Inlined(graph)
            }
        };
        Ok((placed, self.interface_warnings.clone()))
    }

    /// It placed as the function of its role inputs, labelled `label`, its other inputs bound as
    /// `bound` says ([`InlinedOutput::FunctionOfRoleInputs`]): an inlined scene's graph. An
    /// internal error for a called scene, which no wire passes as a function.
    pub fn place_as_function_of_role_inputs(
        &self,
        label: impl Into<String>,
        bound: &BoundTypes,
    ) -> Result<HirGraph> {
        let Linkage::Inlined(graph) = &self.linkage else {
            return Err(utils::internal_error!(
                "'{}', a called scene, passed as the function of its role inputs",
                self.name
            ));
        };
        let mut graph = graph.build(bound, InlinedOutput::FunctionOfRoleInputs)?;
        graph.label = Some(label.into());
        Ok(graph)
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
    /// only its interface reads compiles nothing again.
    pub fn insert_keeping_compiles(&mut self, mut scene: Scene) {
        if let Some(replaced) = self.scenes.get(&scene.id)
            && replaced.compile_hash() == scene.compile_hash()
            && let Linkage::Called(callees) = &mut scene.linkage
            && let Linkage::Called(replaced) = &replaced.linkage
        {
            callees.compiled = replaced.compiled.clone();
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

    /// Whether one of its scenes is pending (`Scene::pending`): a scene placing it then is too.
    pub fn any_pending(&self) -> bool {
        (self.scenes.values()).any(|scene| scene.interface.is_pending())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::hir_graph::HirGraph;
    use compiler::ir::HirConstant;
    use compiler::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
    use compiler::table::{HirKeepFirstRows, HirLoadCsv};
    use runtime::operations::Executable;
    use runtime::operations::prelude::DtyInteger;
    use slots::prelude::{IntegerValue, NumberValue, PathValue};
    use slots::{
        AcceptedEncodings, BoundTypes, BundleContract, Encoding, InputSlot, InputSlotContract,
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
                functions: Vec::new(),
            };
            Ok((interface, Vec::new()))
        }

        fn load(&self, _: &str) -> Result<Loaded> {
            Ok(Loaded::called(self.interface()?))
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
            functions: Vec::new(),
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
                .0
                .into_call()
                .unwrap(),
        );
        graph.add_node(
            second
                .place("second", &BoundSlots::default(), UpdateRate::EveryFrame)
                .unwrap()
                .0
                .into_call()
                .unwrap(),
        );
        graph.set_output(first.output_pin().unwrap());
        let (executable, _) = tasks
            .run_and_wait("build", move |task| async move {
                compiler::compile_root(Box::new(graph), &task).await
            })
            .unwrap();
        tasks.shutdown();
        executable
    }

    #[test]
    fn two_scenes_of_the_same_content_share_one_compile_in_flight() {
        let source = Counted::default();
        let first = Scene::from_source(ID, "a", SceneHashes::of_whole_source(7), source.clone());
        let second = Scene::from_source(ID, "a", SceneHashes::of_whole_source(7), source.clone());
        let _executable = compile_both_at_once(&first, &second);
        assert_eq!(source.compiles.load(Ordering::Relaxed), 1);
        assert!(
            first
                .callee_for(&BoundSlots::default())
                .unwrap()
                .compiled()
                .is_ok()
        );
        assert!(
            second
                .callee_for(&BoundSlots::default())
                .unwrap()
                .compiled()
                .is_ok()
        );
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
                    .bind(None, |_| table.pin_type().as_data_slot().cloned())
                    .unwrap(),
            );
            let (call, _) = scene
                .place(
                    format!("first rows {index}"),
                    &bound,
                    UpdateRate::EveryFrame,
                )
                .unwrap();
            let mut call = call.into_call().unwrap();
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
                .unwrap()
                .is_same(&scene.callee_for(&placed[1]).unwrap())
        );
        assert!(
            !scene
                .callee_for(&placed[0])
                .unwrap()
                .is_same(&scene.callee_for(&placed[2]).unwrap())
        );
        let tasks = Tasks::new(Config {
            cpu_workers: 1,
            blocking_workers: 0,
            worker_stack_size: None,
        })
        .unwrap();
        let _executable = tasks
            .run_and_wait("build", move |task| async move {
                compiler::compile_root(Box::new(graph), &task).await
            })
            .unwrap();
        tasks.shutdown();
        assert_eq!(source.compiles.load(Ordering::Relaxed), 2);
        for bound in &placed {
            assert!(scene.callee_for(bound).unwrap().compiled().is_ok());
        }
    }

    /// A scene keeps its callee while something holds it - a graph placing it, an executable
    /// linking it - and compiles anew once the last of them is gone.
    #[test]
    fn a_scene_keeps_a_callee_while_something_holds_it() {
        let source = Counted::default();
        let scene = Scene::from_source(ID, "a", SceneHashes::of_whole_source(7), source.clone());
        let other = Scene::from_source(SceneId::from_raw(2), "b", SceneHashes::of_whole_source(8), source.clone());
        let executable = compile_both_at_once(&scene, &other);
        assert_eq!(source.compiles.load(Ordering::Relaxed), 2);
        let held = scene.callee_for(&BoundSlots::default()).unwrap();
        assert!(held.compiled().is_ok());
        drop((held, executable));
        assert!(
            scene
                .callee_for(&BoundSlots::default())
                .unwrap()
                .compiled()
                .is_err()
        );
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
                let bound =
                    BoundSlots::of_types(interface.bind(None, |_| Some(table.clone())).unwrap());
                let callee = scene.callee_for(&bound).unwrap();
                (bound, callee)
            })
            .collect();
        for (bound, callee) in &callees {
            assert!(scene.callee_for(bound).unwrap().is_same(callee));
        }
    }

    /// A format placing its scenes inlined: a constant, read once, when the scene is made, its
    /// graph built for each placement.
    #[derive(Debug, Default)]
    struct InlinedConstant {
        loads: AtomicUsize,
    }

    impl SceneFormat for InlinedConstant {
        fn interface(&self) -> Result<(Interface, Vec<Error>)> {
            Counted::default().interface()
        }

        fn load(&self, _: &str) -> Result<Loaded> {
            self.loads.fetch_add(1, Ordering::Relaxed);
            let build = |_: &BoundTypes, _: InlinedOutput| {
                let mut graph = HirGraph::new();
                let constant = graph.add_node(HirConstant::new(NumberValue(1.0)));
                graph.set_output(constant);
                Ok(graph)
            };
            Ok(Loaded {
                linkage: Linkage::Inlined(InlinedGraph::new(build)),
                ..Loaded::called(self.interface()?)
            })
        }

        async fn build_graph(
            &self,
            _: &str,
            _: &BoundSlots,
            _: &TaskContext,
        ) -> Result<(HirGraph, Vec<Error>)> {
            panic!("an inlined scene compiles in the graph placing it");
        }
    }

    /// Each placement of an inlined scene builds its graph, labelled as placed, from what was read
    /// when it was made; nothing calls it.
    #[test]
    fn an_inlined_scene_is_placed_as_its_graph() {
        let source = Arc::new(InlinedConstant::default());
        let scene =
            Scene::from_shared_source(ID, "one", SceneHashes::of_whole_source(7), source.clone());
        for label in ["first", "second"] {
            let (placed, _) = scene
                .place(label, &BoundSlots::default(), UpdateRate::EveryFrame)
                .unwrap();
            let Linkage::Inlined(graph) = placed else {
                panic!("an inlined scene is placed as its graph");
            };
            assert_eq!(graph.label.as_deref(), Some(label));
        }
        assert_eq!(source.loads.load(Ordering::Relaxed), 1);
        assert!(scene.callee_for(&BoundSlots::default()).is_err());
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
        let callee = |scenes: &Scenes| {
            scenes
                .get(ID)
                .unwrap()
                .callee_for(&BoundSlots::default())
                .unwrap()
        };
        let mut scenes = Scenes::new();
        scenes.insert_keeping_compiles(derived(1, 1));
        let first = callee(&scenes);
        scenes.insert_keeping_compiles(derived(2, 1));
        assert!(callee(&scenes).is_same(&first));
        scenes.insert_keeping_compiles(derived(3, 2));
        assert!(!callee(&scenes).is_same(&first));
    }
}
