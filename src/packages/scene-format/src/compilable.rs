use crate::{Placing, SceneFormat, SceneId};
use compiler::hir_graph::{ErasedHirNode, HirGraph};
use compiler::ir::HirCall;
use compiler::ir::UpdateRate;
use compiler::{BoundSlots, Callee};
use derivative::Derivative;
use slots::Interface;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use utils::{Error, OptionExt, Result, session_hash, unsupported_error};

/// A scene ready to be placed in a graph: its interface, and how it is placed, as its format
/// decides ([`SceneFormat::placing`]). Called, through its [`Callee`]s, one per [`BoundSlots`]
/// (the types its generic inputs are bound to, the scenes picked for its function slots; one
/// for a scene with neither), each compiled once, in a task of its own, by the
/// first compile of a graph placing it so, and shared by every such
/// placement and every compile while it lives. Or inlined, its graph, built when it is made,
/// copied into each graph placing it. A clone shares the interface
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
    /// An error when the scene does not load: shown on the UiNodes placing it.
    interface: Result<Arc<Interface>>,
    /// What its interface loaded differently from what its source asked for
    /// (an ISF of an unsupported version read as V2).
    interface_warnings: Vec<Error>,
    hashes: SceneHashes,
    compiled: Compiled,
}

/// How a [`Scene`] is compiled with the graphs placing it.
#[derive(Clone, Derivative)]
#[derivative(Debug)]
enum Compiled {
    /// Called, compiled on its own.
    Called {
        /// By what they are compiled for, each made on the first placement
        /// binding it, the least recently placed first. Keyed by the scene's
        /// id, compile hash and bound slots, so two scenes of the same content
        /// share one compile in flight. See `230-Scene Compiles as Tasks.md`.
        callees: Arc<Mutex<Vec<(BoundSlots, Callee)>>>,
        #[derivative(Debug = "ignore")]
        new_callee: Arc<NewCallee>,
    },
    /// Its graph, which each placement copies into the graph placing it, or why it was not
    /// built.
    Inlined(Result<Arc<HirGraph>>),
}

/// A scene placed in a graph, as its format places it ([`SceneFormat::placing`]): a HirNode to
/// wire, its inputs named after its interface's, then add.
#[derive(Debug, Clone)]
#[expect(
    clippy::large_enum_variant,
    reason = "returned to be matched at once, never stored"
)]
pub enum Placed {
    /// A call of its callee, compiled on its own.
    Call(HirCall),
    /// A copy of its graph, which expanding the graph placing it flattens into it: the
    /// ValueFunctions at its outputs splice into their consumers.
    Inlined(HirGraph),
}

impl Placed {
    /// The call placing a scene that is called; an internal error on one that is inlined, for a
    /// caller handling calls only.
    pub fn into_call(self) -> Result<HirCall> {
        match self {
            Placed::Call(call) => Ok(call),
            Placed::Inlined(graph) => Err(utils::internal_error!(
                "the scene {:?} is inlined, but is placed as a call",
                graph.label
            )),
        }
    }
}

/// How many callees a scene keeps, the least recently placed dropped first:
/// a generic scene would otherwise keep a compile for every type it was ever
/// bound to (`Scene::callee_for`).
const KEPT_CALLEES: usize = 16;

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
    /// compiles to: its interface read now (a GLSL scene's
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
        // A default or an identity outside its input's domain is refused
        // here, whatever the format: the scene does not load.
        let (interface, interface_warnings) = match source.interface() {
            Ok((interface, warnings)) => match interface.verify_values() {
                Ok(()) => (Ok(Arc::new(interface)), warnings),
                Err(error) => (Err(error), warnings),
            },
            Err(error) => (Err(error), Vec::new()),
        };
        let compiled = match source.placing(&name) {
            Ok(Placing::Inlined(graph)) => Compiled::Inlined(Ok(Arc::new(graph))),
            // Only building an inlined graph fails: shown on the UiNodes placing it.
            Err(error) => Compiled::Inlined(Err(error)),
            Ok(Placing::Called) => Self::called(id, &name, hashes, source),
        };
        Self {
            id,
            name,
            interface,
            interface_warnings,
            hashes,
            compiled,
        }
    }

    /// The compiles of a scene called, `id` of `source`, named `name`.
    fn called<S: SceneFormat + Send + Sync + 'static>(
        id: SceneId,
        name: &str,
        hashes: SceneHashes,
        source: Arc<S>,
    ) -> Compiled {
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
        Compiled::Called {
            callees: Arc::default(),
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
            compiled: Compiled::Called {
                callees: Arc::default(),
                new_callee: Arc::new(new_callee),
            },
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

    /// Its interface, or why it does not load.
    pub fn interface(&self) -> Result<&Arc<Interface>> {
        self.interface.as_ref().map_err(Error::clone)
    }

    /// Its compile for `bound`, which every UiNode placing it so shares.
    /// It keeps those of its [`KEPT_CALLEES`] latest placements only: a
    /// placement whose callee it dropped gets a new one, which compiles
    /// again (`260-Generic Interfaces.md`). Errs on a scene inlined, which compiles in the graph
    /// placing it only.
    pub fn callee_for(&self, bound: &BoundSlots) -> Result<Callee> {
        let Compiled::Called {
            callees,
            new_callee,
        } = &self.compiled
        else {
            return Err(unsupported_error!(
                "calling the scene '{}', which only a graph placing it compiles",
                self.name
            ));
        };
        let mut callees = utils::lock(callees);
        let callee = match callees.iter().position(|(of, _)| of == bound) {
            Some(index) => callees.remove(index).1,
            None => new_callee(bound),
        };
        callees.push((bound.clone(), callee.clone()));
        if callees.len() > KEPT_CALLEES {
            callees.remove(0);
        }
        Ok(callee)
    }

    /// It placed in a graph, labelled `label`, its generic slots bound as
    /// `bound` says (`Interface::bind`, a scene picked per function slot): a
    /// `HirCall` compiling with the graph holding the call, once for those, stepping its callee
    /// at `update_rate`; or a copy of its graph, inlined, which steps with the graph placing it.
    /// Also what its interface loaded
    /// differently from what its source asked for, for the app to show on
    /// the UiNode; what it compiled degraded comes from the compile.
    pub fn place(
        &self,
        label: impl Into<String>,
        bound: &BoundSlots,
        update_rate: UpdateRate,
    ) -> Result<(Placed, Vec<Error>)> {
        let interface = self.interface()?;
        let placed = match &self.compiled {
            Compiled::Called { .. } => Placed::Call(HirCall::new(
                label,
                interface,
                &bound.types,
                self.callee_for(bound)?,
                update_rate,
            )?),
            // TODO(Functions) a generic Brick, built against the types it is bound to (step 3c).
            Compiled::Inlined(graph) => {
                let mut graph = HirGraph::clone(graph.as_ref().map_err(Error::clone)?);
                graph.label = Some(label.into());
                Placed::Inlined(graph)
            }
        };
        Ok((placed, self.interface_warnings.clone()))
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
    /// The scene of the project each function an unwired input places is, by its library path
    /// (`slots::InputSlot::default_function`): the copy the project made of it, hidden.
    default_functions: BTreeMap<String, SceneId>,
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
            && let Compiled::Called { callees, .. } = &mut scene.compiled
            && let Compiled::Called {
                callees: replaced, ..
            } = &replaced.compiled
        {
            *callees = replaced.clone();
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

    /// Only the scenes of `ids` it holds, and the default functions among them.
    pub fn subset(&self, ids: impl IntoIterator<Item = SceneId>) -> Self {
        let scenes: BTreeMap<SceneId, Scene> = ids
            .into_iter()
            .filter_map(|id| Some((id, self.scenes.get(&id)?.clone())))
            .collect();
        let default_functions = (self.default_functions.iter())
            .filter(|(_, id)| scenes.contains_key(id))
            .map(|(path, id)| (path.clone(), *id))
            .collect();
        Self {
            scenes,
            default_functions,
        }
    }

    /// Makes `scene` what an unwired input naming the function at the library path `path`
    /// places.
    pub fn set_default_function(&mut self, path: impl Into<String>, scene: SceneId) {
        self.default_functions.insert(path.into(), scene);
    }

    /// Replaces every default function with `default_functions`, by library path.
    pub fn set_default_functions(&mut self, default_functions: BTreeMap<String, SceneId>) {
        self.default_functions = default_functions;
    }

    /// The scene an unwired input naming the function at the library path `path` places; `None`
    /// when the project holds no copy of it.
    pub fn default_function(&self, path: &str) -> Option<SceneId> {
        self.default_functions.get(path).copied()
    }

    /// `ids`, and every default function their inputs may place, theirs included: what placing
    /// them may run.
    pub fn with_default_functions(
        &self,
        ids: impl IntoIterator<Item = SceneId>,
    ) -> BTreeSet<SceneId> {
        let mut found = BTreeSet::new();
        let mut to_visit: Vec<SceneId> = ids.into_iter().collect();
        while let Some(id) = to_visit.pop() {
            if !found.insert(id) {
                continue;
            }
            let Some(interface) = self.interface(id) else {
                continue;
            };
            to_visit.extend(
                (interface.inputs.iter())
                    .filter_map(|input| self.default_function(input.default_function.as_deref()?)),
            );
        }
        found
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
    use compiler::hir_graph::HirGraph;
    use compiler::ir::HirConstant;
    use compiler::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
    use compiler::table::{HirKeepFirstRows, HirLoadCsv};
    use runtime::operations::prelude::DtyInteger;
    use slots::prelude::{IntegerValue, NumberValue, PathValue};
    use slots::{
        Accepts, BundleContract, Encoding, InputSlot, InputSlotContract, IntWidth, LeafType,
        Member, OutputSlot, OutputSlotContract, Produces, SlotId, SlotType, Table, ValueType,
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
                    Produces::AtRuntime,
                ))],
                functions: Vec::new(),
            };
            Ok((interface, Vec::new()))
        }

        fn placing(&self, _: &str) -> Result<Placing> {
            Ok(Placing::Called)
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
            let Some(bundle) = table.pin_type().as_slot().and_then(SlotType::as_table) else {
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
    fn compile_both_at_once(first: &Scene, second: &Scene) {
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
        let first = Scene::from_source(ID, "a", SceneHashes::of_whole_source(7), source.clone());
        let second = Scene::from_source(ID, "a", SceneHashes::of_whole_source(7), source.clone());
        compile_both_at_once(&first, &second);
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
        let interface = scene.interface().unwrap().clone();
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
                    .bind(|_| table.pin_type().as_slot().cloned())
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
        tasks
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

    /// A generic scene placed on more types than it keeps callees for drops
    /// the least recently placed: placing it so again makes a new one.
    #[test]
    fn a_scene_keeps_the_callees_of_its_latest_placements_only() {
        let source = Counted {
            keeps_first_rows: true,
            ..Counted::default()
        };
        let scene = Scene::from_source(ID, "first rows", SceneHashes::of_whole_source(7), source);
        let interface = scene.interface().unwrap().clone();
        let bound: Vec<BoundSlots> = (0..=KEPT_CALLEES)
            .map(|index| {
                let column = Member {
                    id: SlotId::new(format!("x{index}")).unwrap(),
                    slot_type: SlotType::column_of(ValueType::Number),
                    role: None,
                };
                let table = Table::new(vec![column], vec![]).unwrap().slot_type();
                BoundSlots::of_types(interface.bind(|_| Some(table.clone())).unwrap())
            })
            .collect();
        let first = scene.callee_for(&bound[0]).unwrap();
        let latest: Vec<Callee> = bound[1..]
            .iter()
            .map(|bound| scene.callee_for(bound).unwrap())
            .collect();
        assert!(!scene.callee_for(&bound[0]).unwrap().is_same(&first));
        let last = bound.last().unwrap();
        assert!(
            scene
                .callee_for(last)
                .unwrap()
                .is_same(latest.last().unwrap())
        );
    }

    /// A format placing its scenes inlined: a constant, its graph built once, when the scene is
    /// made.
    #[derive(Debug, Default)]
    struct InlinedConstant {
        builds: AtomicUsize,
    }

    impl SceneFormat for InlinedConstant {
        fn interface(&self) -> Result<(Interface, Vec<Error>)> {
            Counted::default().interface()
        }

        fn placing(&self, _: &str) -> Result<Placing> {
            self.builds.fetch_add(1, Ordering::Relaxed);
            let mut graph = HirGraph::new();
            let constant = graph.add_node(HirConstant::new(NumberValue(1.0)));
            graph.set_output(constant);
            Ok(Placing::Inlined(graph))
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

    /// Each placement of an inlined scene copies the graph built when it was made, labelled as
    /// placed; nothing calls it.
    #[test]
    fn an_inlined_scene_is_placed_as_a_copy_of_its_graph() {
        let source = Arc::new(InlinedConstant::default());
        let scene =
            Scene::from_shared_source(ID, "one", SceneHashes::of_whole_source(7), source.clone());
        for label in ["first", "second"] {
            let (placed, _) = scene
                .place(label, &BoundSlots::default(), UpdateRate::EveryFrame)
                .unwrap();
            let Placed::Inlined(graph) = placed else {
                panic!("an inlined scene is placed as its graph");
            };
            assert_eq!(graph.label.as_deref(), Some(label));
        }
        assert_eq!(source.builds.load(Ordering::Relaxed), 1);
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
