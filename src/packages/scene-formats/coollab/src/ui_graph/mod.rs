//! The graph the user authored in the UI, in a form no UI framework appears in,
//! and its translation into a `DataGraph` for `compiler` to compile.
//!
//! The editor flattens its own node-graph widget into a [`UiGraph`]; everything
//! from there on - placing each UiNode's scene as a call, wiring pins, deciding
//! what feeds the pins the user left alone - happens here, so it is testable
//! without a UI.
//!
//! A graph is a scene (`GraphScene`): its Input UiNodes are its inputs, each
//! a parameter of the graph it is built into ([`build_scene_graph`]), and
//! its Output UiNodes its outputs, each giving what is wired into it. Shown
//! on its own ([`build_preview_graph`]), nothing feeds its inputs: each
//! gives its default, as a pin left unwired does. Its Time, Date and Render
//! Size Input UiNodes read the graph's inherited inputs, its role
//! parameters; its Value UiNodes an entry of the simulation's value store
//! each, which the app writes, so editing one never recompiles. An input
//! left unwired reads an entry of its own too, keyed by the authored scene,
//! the UiNode and the input (`ValueKey::UnwiredNodeInput`): two placements
//! of one scene keep separate values, and a rename keeps them.
//!
//! A Bundle pin the user split shows its members as pins of their own. A
//! wire from a member of an output reads that member alone (a
//! `DtnBundleMember`, which costs nothing at runtime: codegen picks the
//! member's operand). A split input is composed (a `DtnBundle`) from what is
//! wired into each of its members, the others taken from what is wired into
//! the input whole, its *rest*: wiring a member overrides that member of the
//! rest.
//!
//! A scene with generic inputs is bound, as its UiNode is placed, to the
//! types of what is wired into them (`Interface::bind`): its producers are
//! placed first, so each is already bound, and a chain of UiNodes keeping
//! "the same Table" carries its exact type through. A scene calling a
//! function is bound to the scene the user picked for each of its function
//! slots (`slots::FunctionSlot`), which must fit it, at the types bound.
//!
//! A Table, or one of its columns, wired into an input taking one value
//! applies the UiNode to every row (an implicit map, `DtnForEachRow`): that
//! input reads one row at a time, the inputs wired a single value give it
//! to every row, and each output of the UiNode is a column, one value per
//! row - a wire from it carries the column, which a next UiNode taking one
//! value applies itself to in turn. What is bound and which inputs read rows
//! is the UiNode's `slots::Placement` (`Interface::placement`): the one rule
//! its pins' types follow.
//!
//! A wire plugs as `slots::plug` says: a subtype as it is, the compiler
//! converting it like every subtype (`insert_conversions`), a plug with
//! several readings through the conversion the user chose on the wire
//! (`UiConnection::conversion`), or each part's default, made an explicit
//! conversion DataNode here. A wire `plug` refuses is an error naming the
//! UiNodes that could bridge it.

mod particle_resolution;
mod particles;
mod place;
#[cfg(test)]
mod tests;
mod wiring;

pub use compiler::particles::ColumnOverride;
pub use particle_resolution::{
    ParticleHint, TurnOff, overridden_columns, particle_hints, resolve_particle_conflicts,
    turn_off_in,
};
pub use particles::{
    INCLUDE_RENDERERS, MIN_RATE_INPUT, ParticleRole, ParticleSceneParts,
    build_particle_preview_graph, include_renderers_id, makes_no_particles, particle_role,
    particle_rules_min_rate, particle_sources, renderer_table_input,
    shows_only_with_its_particle_scene,
};
pub(crate) use particles::{
    ParticleSystemUiNodes, build_particle_scene_graph, pack_pins, particle_scene_interface,
};

use crate::ui_node_kind::split_hashes;
use crate::{OutputDeclaration, UiNodeKind};
use compiler::BoundSlots;
use compiler::data_graph::DataGraph;
use compiler::ir::UpdateRate;
use compiler::particles::ParticleFilter;
use compiler::pin::{OutputPin, OutputPins, TypedAtConstruction};
use place::place_ui_node;
use runtime::NodeId;
use scene_format::{CallableScenes, SceneId};
use slots::prelude::{FrequencyValue, Value, ValueRef, hash_value};
use slots::{
    BoundTypes, Conversion, InheritedRole, Interface, OutputSlot, Role, SimpleType, SlotId,
    SlotPath,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use utils::{Error, OptionExt, Result, internal_error, user_error};

/// Addresses a UiNode within one [`UiGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UiNodeIndex(pub usize);

/// One UiNode the user placed on the canvas.
#[derive(Debug, Clone)]
pub struct UiNode {
    /// What errors and profiles call it. Display only: two UiNodes may
    /// share one.
    pub instance_label: String,
    /// Which UiNode it is, across every edit: what its scene's state is kept
    /// under, what the values of its inputs left unwired are keyed by, and
    /// what its errors and warnings point at.
    pub id: NodeId,
    pub kind: UiNodeKind,
    /// How often it steps its scene, and at what rate: a constant, which
    /// placing it wires into its call's rate pin.
    // TODO(Time) once the rate has its UI, make it a value of the call set
    // from the UiNode's inspector instead of a constant; the editor sets none
    // yet.
    pub update_rate: UpdateRate<FrequencyValue>,
    /// The Bundle inputs, and members of them, the user split into their
    /// members' pins. Each member left unwired takes the rest's, or with no
    /// rest wired is plugged as an unwired input is. One its scene no longer
    /// declares, or no longer as a Bundle, is read as not split.
    pub split_inputs: BTreeSet<SlotPath>,
    /// An Input's: the default set on it, which its graph's interface gives
    /// the UiNodes placing it; `None` for any other, and for an Input
    /// whose type no value sets.
    pub input_default: Option<Value>,
    /// Whether it takes part: a disabled rule or Table of particles is left
    /// out of its particle system, kept with its wiring. Every other UiNode
    /// is enabled.
    // TODO(Editor) a disabled UiNode of a graph scene bypassed.
    pub enabled: bool,
    /// The values set on its compile-time inputs (a rule's `drive_<role>`
    /// toggles), by slot: compiled into what it compiles to, so changing one
    /// recompiles. One not set takes its slot's default.
    pub compile_time_values: BTreeMap<SlotId, Value>,
    /// Which particles a rule's stages run on, or a renderer draws, its sources by the UiNode
    /// placing each in its particle scene: every particle for any other UiNode.
    pub filter: ParticleFilter<NodeId>,
}

impl UiNode {
    /// As [`UiNodeKind::hash_split`], its default only read by its graph's
    /// interface.
    fn hash_split(&self, compiled: &mut impl Hasher, interface_only: &mut impl Hasher) {
        let UiNode {
            instance_label,
            id,
            kind,
            update_rate,
            split_inputs,
            input_default,
            enabled,
            compile_time_values,
            filter,
        } = self;
        (instance_label, id, update_rate.map(|_| ()), split_inputs).hash(compiled);
        (enabled, filter).hash(compiled);
        for (slot, value) in compile_time_values {
            slot.hash(compiled);
            hash_value(value, compiled);
        }
        if let Some(rate) = update_rate.rate() {
            hash_value(ValueRef::Frequency(rate), compiled);
        }
        kind.hash_split(input_default.as_ref(), compiled, interface_only);
    }
}

/// A wire, from an output of a UiNode, or a member of one, to an input of
/// another, or a member of one. `from_output` and `to_input` are the output
/// and the input by `SlotPath`, never by position: an index breaks as soon
/// as the scene gains a pin, silently re-pointing every wire after it
/// (`173-Editor Graph Preview.md`).
#[derive(Debug, Clone, Hash)]
pub struct UiConnection {
    pub from: UiNodeIndex,
    pub from_output: SlotPath,
    pub to: UiNodeIndex,
    pub to_input: SlotPath,
    /// The conversion the user chose on it (`slots::plug`'s, its choices
    /// made); `None` for each part's default. One no longer offered - the
    /// types changed - falls back to the default, with a warning.
    pub conversion: Option<Conversion>,
}

#[derive(Debug, Clone)]
pub struct UiGraph {
    /// The authored scene it is: what keys the values of its UiNodes' inputs
    /// left unwired, with each UiNode's id.
    pub scene: SceneId,
    pub nodes: Vec<UiNode>,
    pub connections: Vec<UiConnection>,
}

#[cfg(test)]
impl UiGraph {
    /// The graph of `scene` holding a UiNode of each of `kinds`, the n-th of
    /// id `0:n` labelled "node n", unwired.
    pub(crate) fn of_kinds(scene: SceneId, kinds: Vec<UiNodeKind>) -> Self {
        UiGraph {
            scene,
            nodes: (kinds.into_iter().zip(1..))
                .map(|(kind, counter)| UiNode {
                    instance_label: format!("node {counter}"),
                    id: NodeId::new(0, counter),
                    kind,
                    update_rate: UpdateRate::EveryFrame,
                    split_inputs: BTreeSet::new(),
                    input_default: None,
                    enabled: true,
                    compile_time_values: Default::default(),
                    filter: Default::default(),
                })
                .collect(),
            connections: Vec::new(),
        }
    }
}

impl UiGraph {
    /// What of it its compiled module depends on, for one session: a change
    /// recompiles it. All of it but what [`Self::interface_only_hash`]
    /// covers.
    pub fn compile_hash(&self) -> u64 {
        self.hashes().0
    }

    /// What of it only its interface (as a scene, `graph_interface`) and
    /// its UiNodes' Inspectors read, for one session: its Inputs' defaults
    /// and its editing specs. A change derives the interface again and
    /// compiles nothing.
    pub fn interface_only_hash(&self) -> u64 {
        self.hashes().1
    }

    fn hashes(&self) -> (u64, u64) {
        let UiGraph {
            scene,
            nodes,
            connections,
        } = self;
        split_hashes(|compiled, interface_only| {
            (scene, connections).hash(compiled);
            for node in nodes {
                node.hash_split(compiled, interface_only);
            }
        })
    }

    /// Its Output UiNodes, and what each declares.
    pub fn output_nodes(&self) -> impl Iterator<Item = (UiNodeIndex, &OutputDeclaration)> {
        self.nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| Some((UiNodeIndex(index), node.kind.as_output()?)))
    }
}

/// Where a graph's Input UiNodes take what they give from.
enum InputsFrom {
    /// The graph's parameters, by input id: a graph placed in another.
    Parameters(BTreeMap<SlotId, OutputPin<TypedAtConstruction>>),
    /// Their defaults: a graph shown on its own.
    Defaults,
}

/// What lowering some UiNodes built: the graph, the outputs of each UiNode
/// built, and the warnings of the UiNodes' scenes and wires.
struct Lowered {
    graph: DataGraph,
    producers: HashMap<UiNodeIndex, OutputPins>,
    warnings: Vec<Error>,
}

/// The `DataGraph` of `ui_graph` as a scene of `interface` (its
/// `graph_interface`), compiled for `bound`: a parameter per input of
/// `interface`, in order, read by its Input UiNode; an output per output, what is wired into its Output
/// UiNode. UiNodes no output depends on are ignored rather than compiled and
/// discarded. A user error for a graph with no Output UiNode, or one with
/// nothing wired into it.
///
/// Each UiNode calls its scene, which compiles with the graph, the first time
/// a compile reaches it, and once for every compile against the same
/// `scenes`. Input pins the user left unwired are filled in here: image pins
/// transparent, value pins with a read of their entry of the value store,
/// which the user can then drive.
/// Also what each UiNode's scene loaded differently from what it asked for.
/// Every error and warning of a UiNode, here or in the compile, carries the
/// UiNode's `NodeId`, for a UI to point at it.
pub fn build_scene_graph(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    interface: &Interface,
    bound: &BoundSlots,
) -> Result<(DataGraph, Vec<Error>)> {
    let mut graph = DataGraph::new();
    // Its inherited roles too, before any UiNode is lowered, in the
    // interface's order: what a call passes them by.
    let (parameters, _) = graph.declare_parameters(&interface.inputs, &bound.types)?;
    let parameters = interface
        .positional_inputs()
        .map(|input| input.contract.id.clone())
        .zip(parameters)
        .collect();
    let outputs: BTreeMap<&SlotId, (UiNodeIndex, &OutputDeclaration)> = ui_graph
        .output_nodes()
        .map(|(index, output)| (&output.id, (index, output)))
        .collect();
    if outputs.is_empty() {
        return Err(user_error!("the scene has no Output node")
            .fix("add an Output node, and wire what the scene makes into it"));
    }
    let wanted: Vec<UiNodeIndex> = outputs.values().map(|(index, _)| *index).collect();
    let mut lowered = lower(
        ui_graph,
        scenes,
        &[],
        &wanted,
        graph,
        &InputsFrom::Parameters(parameters),
    )?;
    for output in &interface.outputs {
        let (index, declaration) =
            outputs.get(&output.contract.id).with_internal_context(|| {
                format!("no Output node declares '{}'", output.contract.id)
            })?;
        let producer = lowered
            .producers
            .get(index)
            .internal_context("an Output node was not built")?
            .output_pin()?;
        verify_shows_its_declared_kind(declaration, output, &bound.types, &producer)?;
        lowered
            .graph
            .add_output(output.contract.id.as_str(), producer);
    }
    verify_reads_only_declared_roles(&lowered.graph, interface)?;
    Ok((lowered.graph, lowered.warnings))
}

/// Errs, as our bug, when the image Output UiNode declaring `declaration`
/// shows another colour kind, `producer` wired into it, than the output
/// `output` of its graph's interface declares at a placement binding
/// `bound_types` (`graph_interface`'s prediction missed it): its caller
/// would tonemap a `Color`, or show `Radiance` untonemapped.
fn verify_shows_its_declared_kind(
    declaration: &OutputDeclaration,
    output: &OutputSlot,
    bound_types: &BoundTypes,
    producer: &OutputPin<TypedAtConstruction>,
) -> Result<()> {
    let Some(shown) = declaration.shown_kind(producer.data_type().as_slot().cloned()) else {
        return Ok(());
    };
    let declared = output.contract.bound_type(bound_types)?;
    match declared.as_simple().map(SimpleType::kind) {
        Some(kind) if *kind == shown => Ok(()),
        _ => Err(internal_error!(
            "the output '{}' is declared a {declared}, but shows an image of {shown:?}",
            output.contract.id
        )),
    }
}

/// Errs, as our bug, when lowering an authored scene read an inherited role its
/// `interface` does not list (`graph_interface`'s prediction missed it): the
/// calls placing it would pass one argument fewer than its function takes.
fn verify_reads_only_declared_roles(graph: &DataGraph, interface: &Interface) -> Result<()> {
    let declared: Vec<&InheritedRole> = interface
        .inputs
        .iter()
        .filter_map(|input| input.contract.role.as_ref().and_then(Role::inherited))
        .collect();
    if let Some(role) = graph
        .role_parameters()
        .into_iter()
        .find(|role| !declared.contains(role))
    {
        return Err(internal_error!(
            "the scene reads the inherited input '{}', which its interface does not declare",
            role.slot_id()
        ));
    }
    Ok(())
}

/// The `DataGraph` showing what the UiNode `previewed` of `ui_graph` gives,
/// its Input UiNodes at their defaults: the graph shown on its own. Only
/// what `previewed` depends on is built: its first image output is what the
/// graph outputs, or its first output when it has no image. As
/// [`build_scene_graph`] otherwise.
pub fn build_preview_graph(
    ui_graph: &UiGraph,
    previewed: UiNodeIndex,
    scenes: &CallableScenes,
) -> Result<(DataGraph, Vec<Error>)> {
    let mut lowered = lower(
        ui_graph,
        scenes,
        &[],
        &[previewed],
        DataGraph::new(),
        &InputsFrom::Defaults,
    )?;
    // TODO(Editor) the output shown picked among the previewed UiNode's, as
    // the Preview tab picks among a scene's Output UiNodes.
    let outputs =
        (lowered.producers.get(&previewed)).internal_context("the previewed node was not built")?;
    let (_, output) = (outputs.iter())
        .find(|(_, output)| output.data_type().is_image())
        .or_else(|| outputs.iter().next())
        .internal_context("the previewed node has no output")?;
    let output = output.clone();
    lowered.graph.set_output(output);
    Ok((lowered.graph, lowered.warnings))
}

/// The UiNodes `wanted` depend on, built into `graph`, producers first: those of a scene the
/// pack UiNodes `packs` inline (the outermost first), or of the scene compiled when it is empty.
fn lower(
    ui_graph: &UiGraph,
    scenes: &CallableScenes,
    packs: &[NodeId],
    wanted: &[UiNodeIndex],
    mut graph: DataGraph,
    inputs: &InputsFrom,
) -> Result<Lowered> {
    // Dependency-first, so a UiNode's producers already have an address by the
    // time it is added: a `DataGraph` child may only reference earlier children.
    let order = upstream_of(ui_graph, wanted)?;

    let mut producers: HashMap<UiNodeIndex, OutputPins> = HashMap::new();
    let mut warnings = Vec::new();
    for index in order {
        let at_node = |error: Error| match node_at(ui_graph, index) {
            Ok(node) => error
                .context(format!("the node '{}'", node.instance_label))
                .attach(node.id),
            Err(_) => error.context("the node '?'"),
        };
        let node_warnings = place_ui_node(
            ui_graph,
            scenes,
            packs,
            &mut graph,
            &mut producers,
            index,
            inputs,
        )
        .map_err(|error| at_node(error.context("building it")))?;
        warnings.extend(node_warnings.into_iter().map(at_node));
    }
    Ok(Lowered {
        graph,
        producers,
        warnings,
    })
}

/// The pins of a UiNode of `kind`: those of the scene it places, or its own.
fn interface_of<'a>(kind: &UiNodeKind, scenes: &'a CallableScenes) -> Result<Cow<'a, Interface>> {
    match kind.scene() {
        Some(scene) => Ok(Cow::Borrowed(scenes.get(scene)?.interface()?.as_ref())),
        None => Ok(Cow::Owned(kind.own_interface().internal_context(
            "a node placing no scene has pins of its own",
        )??)),
    }
}

fn node_at(ui_graph: &UiGraph, index: UiNodeIndex) -> Result<&UiNode> {
    ui_graph
        .nodes
        .get(index.0)
        .with_internal_context(|| format!("no node at index {}", index.0))
}

/// The UiNodes `wanted` depend on, dependency-first (a post-order walk up
/// the wires). Errors on a cycle, which a `DataGraph` cannot express.
pub(crate) fn upstream_of(ui_graph: &UiGraph, wanted: &[UiNodeIndex]) -> Result<Vec<UiNodeIndex>> {
    let (order, cycle_at) = utils::producers_first(wanted.iter().copied(), |index| {
        ui_graph
            .connections
            .iter()
            .filter(|connection| connection.to == index)
            .map(|connection| connection.from)
            .collect()
    });
    if let Some(index) = cycle_at {
        let name = node_at(ui_graph, index).map_or("?", |node| &node.instance_label);
        return Err(
            user_error!("the nodes form a cycle, passing through '{name}'")
                .fix("remove one of the wires in the loop"),
        );
    }
    Ok(order)
}
