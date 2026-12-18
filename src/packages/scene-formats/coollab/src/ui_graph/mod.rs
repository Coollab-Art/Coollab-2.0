//! The graph the user authored in the UI, in a form no UI framework appears in, and its translation
//! into a `HirGraph` for `compiler` to compile.
//!
//! The editor flattens its own node-graph widget into a [`UiGraph`]; everything from there on -
//! placing each UiNode's scene as a call, wiring pins, deciding what feeds the pins the user left
//! alone - happens here, so it is testable without a UI.
//!
//! A graph is a scene (`GraphScene`): its Input UiNodes are its inputs, each a parameter of the
//! graph it is built into ([`build_scene_graph`]), and its Output UiNodes its outputs, each giving
//! what is wired into it. Shown on its own ([`build_preview_graph`]), nothing feeds its inputs:
//! each gives its default, as a pin left unwired does. Its Time, Date, Render Size and Render
//! Aspect Ratio Input UiNodes read the graph's inherited inputs, its role parameters; its Value
//! UiNodes an entry of the simulation's value store each, which the app writes, so editing one
//! never recompiles. An input left unwired reads an entry of its own too, keyed by the authored
//! scene, the UiNode and the input (`ValueKey::AuthoredValue`): two placements of one scene keep
//! separate values, and a rename keeps them.
//!
//! A Bundle pin the user split shows its members as pins of their own. A wire from a member of an
//! output reads that member alone (a `HirBundleMember`, which costs nothing at runtime: codegen
//! picks the member's operand). A split input is composed (a `HirBundle`) from what is wired into
//! each of its members, the others taken from what is wired into the input whole, its *rest*:
//! wiring a member overrides that member of the rest.
//!
//! A scene with generic inputs is bound, as its UiNode is placed, to the types of what is wired
//! into them (`Interface::bind`): its producers are placed first, so each is already bound, and a
//! chain of UiNodes keeping "the same Table" carries its exact type through. A scene calling a
//! scene on each row of a Table is bound to the scene the user wired or picked for each of its
//! inputs calling one, which must fit it (`slots::InputSlotContract::verify_called_on_rows`), at
//! the types bound.
//!
//! What is bound is the UiNode's `slots::Binding` (`Interface::binding`): the one rule its
//! pins' types follow. A Table, or one of its columns, wired into an input taking one value is
//! refused there.
//!
//! A wire plugs as `slots::plug` says: a subtype as it is, the compiler converting it like every
//! subtype (`insert_conversions`), a plug with several readings through the conversion the user
//! chose on the wire (`UiConnection::conversion`), or each part's default, made an explicit
//! conversion HirNode here. A wire `plug` refuses is an error naming the UiNodes that could be
//! inserted between its ends. A wire `plug` routes through a bridge goes through the placements of
//! its bridge's scenes nested in it (`UiConnection::bridge`, `bridges.rs`).

mod bridges;
mod owned;
mod particles;
mod place;
#[cfg(test)]
mod tests;
mod wiring;

pub use bridges::{BridgedWire, bridge_step_id, bridge_step_pins};
pub use compiler::particles::ColumnOverride;
pub use owned::{
    DefaultToPlace, HeldToPlace, ImplicitRenderer, NestedToPlace, PlacementPlan, PlacementsView,
    ViewedAt, ViewedHolder, ViewedKind, defaults_to_place, implicit_renderer_id, owned_id,
    place_planned, placed_table, places_a_renderer, plan_placements,
};
pub use particles::{
    INCLUDE_RENDERERS, MIN_RATE_INPUT, ParticleHint, ParticleRole, ParticleSceneParts, TurnOff,
    build_particle_preview_graph, include_renderers_id, makes_no_particles, overridden_columns,
    particle_role, resolve_particle_conflicts, turn_off_in,
};
pub(crate) use particles::{
    ParticleSystemUiNodes, build_particle_scene_graph, driven_roles, pack_pins,
    particle_scene_interface, particle_sources,
};

use crate::ui_node_kind::{split_hashes, value_encoding};
use crate::{
    AuthoredSceneKind, CompileTimeValues, InputDeclaration, LayerId, NestedUiPlacement,
    OutputDeclaration, Placement, StoredKind, UiNodeKind,
};
use compiler::BoundSlots;
use compiler::hir_graph::HirGraph;
use compiler::ir::HirValueFunction;
use compiler::particles::ParticleFilter;
use compiler::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
pub(crate) use place::GraphIndex;

pub(crate) use place::{HostScene, SceneLowering};
use runtime::AuthoredId;
use scene_format::{Placed, PlacedAs, SceneId, ScenePlacementId, Scenes, output_stored_at};
use slots::prelude::Value;
use slots::{
    BoundTypes, Conversion, InheritedRole, InputSlot, Interface, LeafType, LibraryEntryId,
    OutputSlot, ResolutionScale, Role, SlotId, SlotPath, SlotType,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use utils::{Error, OptionExt, Result, internal_error, user_error};

runtime::authored_id_type!(
    /// Identifies a UiNode of a graph's canvas, across every edit: what its document keys it by.
    /// A UiNode placing a scene shares its value with its placement's id.
    NodeId
);

impl NodeId {
    /// The id of the placement the canvas UiNode of this id places: a UiNode is the box around its
    /// placement, which shares its value.
    pub fn of_its_placement(self) -> ScenePlacementId {
        ScenePlacementId::from_authored(self.as_authored())
    }

    /// The id of the canvas UiNode placing `placement` ([`Self::of_its_placement`]).
    pub fn placing(placement: ScenePlacementId) -> Self {
        Self::from_authored(placement.as_authored())
    }
}

/// What feeds an input - a UiNode of the canvas, wired into it, or a placement nested in it -
/// and what a planned placement is nested in, a Switcher's layer among them: each by the id only
/// it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Producer {
    UiNode(NodeId),
    Placement(ScenePlacementId),
    /// Holds its transition and its blend, and feeds nothing.
    Layer(LayerId),
}

impl Producer {
    /// The id it is keyed by in a call path, which what it owns derives its own from.
    pub fn as_authored(self) -> AuthoredId {
        match self {
            Producer::UiNode(id) => id.as_authored(),
            Producer::Placement(id) => id.as_authored(),
            Producer::Layer(id) => id.as_authored(),
        }
    }

    /// The canvas UiNode it is; `None` for a nested placement, and a layer.
    pub fn ui_node(self) -> Option<NodeId> {
        match self {
            Producer::UiNode(id) => Some(id),
            Producer::Placement(_) | Producer::Layer(_) => None,
        }
    }
}

impl std::fmt::Display for Producer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Producer::UiNode(id) => write!(formatter, "node {id}"),
            Producer::Placement(id) => write!(formatter, "placement {id}"),
            Producer::Layer(id) => write!(formatter, "layer {id}"),
        }
    }
}

/// Addresses a UiNode within one [`UiGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UiNodeIndex(pub usize);

/// One UiNode the user placed on the canvas.
#[derive(Debug, Clone)]
pub struct UiNode {
    kind: UiNodeKind,
    /// Its id and what is nested in its inputs, for a UiNode intrinsic to its scene; `None` for a
    /// placement, which holds its own ([`Self::id`], [`Self::nested`]).
    intrinsic: Option<Intrinsic>,
    /// The Bundle inputs, and members of them, the user split into their
    /// members' pins. Each member left unwired takes the rest's, or with no
    /// rest wired is plugged as an unwired input is. One its scene no longer
    /// declares, or no longer as a Bundle, is read as not split.
    pub split_inputs: BTreeSet<SlotPath>,
    /// An Input of a value's: the value set on it, which its graph's interface gives the UiNodes
    /// placing it, and it gives shown on its own; `None` for any other, and for one whose type no
    /// value sets. An Input of an image's stand-in function is nested in it
    /// ([`crate::default_function_input`]).
    pub input_default: Option<Value>,
    /// Whether it takes part: a disabled rule or Table of particles is left
    /// out of its particle system, kept with its wiring. Every other UiNode
    /// is enabled.
    // TODO(Editor) a disabled UiNode of a graph scene bypassed.
    pub enabled: bool,
    /// Which particles a rule's stages run on, or a renderer draws, its sources by the UiNode
    /// placing each in its particle scene: every particle for any other UiNode.
    pub filter: ParticleFilter<NodeId>,
}

/// What a UiNode intrinsic to its scene holds that a placement holds itself ([`UiNode::intrinsic`]).
#[derive(Debug, Clone)]
struct Intrinsic {
    id: NodeId,
    nested: BTreeMap<SlotId, NestedUiPlacement>,
}

/// What holds a placement off the canvas and off any input: its graph, as the renderer of its
/// particle scene, or a wire, as a step of its bridge. `W` names the wire: by its target's slot
/// ([`WireInto`]), or as a UI keys it, by its target's pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HeldBy<W = WireInto> {
    /// The renderer drawing its particle scene's particles while it places none of its own
    /// ([`UiGraph::renderer`]).
    Renderer,
    /// The `hop`-th scene the bridge of `wire` routes it through ([`UiConnection::bridge`]).
    BridgeStep { wire: W, hop: u8 },
}

impl<W> HeldBy<W> {
    /// It, its wire named as `name` names it.
    pub fn map_wire<V>(self, name: impl FnOnce(W) -> V) -> HeldBy<V> {
        match self {
            HeldBy::Renderer => HeldBy::Renderer,
            HeldBy::BridgeStep { wire, hop } => HeldBy::BridgeStep {
                wire: name(wire),
                hop,
            },
        }
    }
}

/// A wire, by its target: the input `input` of the UiNode `node`. A wire is keyed by its target,
/// one per input.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WireInto {
    pub node: NodeId,
    pub input: SlotId,
}

impl UiNode {
    /// The UiNode `id` of `kind`, labelled `label` where it places a scene, as placed: stepped
    /// every frame, enabled, nothing split nor set on it.
    pub fn new(id: NodeId, label: impl Into<String>, kind: StoredKind) -> Self {
        Self::of_kind(
            id,
            kind.into_kind(id.of_its_placement(), label, BTreeMap::new()),
        )
    }

    /// As [`Self::new`], of a kind already placed: [`Self::placing`] its placement, which keeps
    /// its own id, else [`Self::intrinsic`] as `id`.
    pub fn of_kind(id: NodeId, kind: UiNodeKind) -> Self {
        match kind {
            UiNodeKind::Placement(placement) => Self::placing(placement),
            kind => Self::intrinsic(id, kind),
        }
    }

    /// The canvas UiNode placing `placement`, its id its placement's.
    pub fn placing(placement: Placement) -> Self {
        Self::of_parts(UiNodeKind::Placement(placement), None)
    }

    /// The UiNode `id` intrinsic to its scene, of `kind`, nothing nested in it. Never of a
    /// placement, which [`Self::of_kind`] places instead.
    fn intrinsic(id: NodeId, kind: UiNodeKind) -> Self {
        let intrinsic = Intrinsic {
            id,
            nested: BTreeMap::new(),
        };
        Self::of_parts(kind, Some(intrinsic))
    }

    fn of_parts(kind: UiNodeKind, intrinsic: Option<Intrinsic>) -> Self {
        UiNode {
            kind,
            intrinsic,
            split_inputs: BTreeSet::new(),
            input_default: None,
            enabled: true,
            filter: ParticleFilter::default(),
        }
    }

    /// Which UiNode it is, across every edit: what its scene's state is kept under, what the
    /// values of its inputs left unwired are keyed by, and what its errors and warnings point at.
    /// Its placement's id, for one placing a scene.
    pub fn id(&self) -> NodeId {
        match &self.kind {
            UiNodeKind::Placement(placement) => NodeId::placing(placement.id),
            _ => self.intrinsic_part().id,
        }
    }

    /// What is nested in its inputs, by input: a placement's, or an Input of an image's function
    /// standing in for its input ([`crate::default_function_input`]).
    pub fn nested(&self) -> &BTreeMap<SlotId, NestedUiPlacement> {
        match &self.kind {
            UiNodeKind::Placement(placement) => &placement.nested,
            _ => &self.intrinsic_part().nested,
        }
    }

    /// As [`Self::nested`], to edit.
    #[expect(
        clippy::unwrap_used,
        reason = "only `Self::intrinsic` builds a UiNode placing no scene, with its `Intrinsic`"
    )]
    pub fn nested_mut(&mut self) -> &mut BTreeMap<SlotId, NestedUiPlacement> {
        match &mut self.kind {
            UiNodeKind::Placement(placement) => &mut placement.nested,
            _ => &mut self.intrinsic.as_mut().unwrap().nested,
        }
    }

    #[expect(
        clippy::unwrap_used,
        reason = "only `Self::intrinsic` builds a UiNode placing no scene, with its `Intrinsic`"
    )]
    fn intrinsic_part(&self) -> &Intrinsic {
        self.intrinsic.as_ref().unwrap()
    }

    /// What it is: a placement, or the kind of UiNode intrinsic to its scene.
    pub fn kind(&self) -> &UiNodeKind {
        &self.kind
    }

    /// The Input it declares, to edit; `None` for any other kind.
    pub fn input_mut(&mut self) -> Option<&mut InputDeclaration> {
        let UiNodeKind::Input(input) = &mut self.kind else {
            return None;
        };
        Some(input)
    }

    /// What errors and profiles call it: its placement's label, or its name and its id.
    pub fn label(&self) -> Cow<'_, str> {
        self.kind.label(self.id())
    }

    /// The scene it places; `None` for a UiNode intrinsic to the scene.
    pub fn placement(&self) -> Option<&Placement> {
        self.kind.placement()
    }

    /// As [`Self::placement`], to edit.
    pub fn placement_mut(&mut self) -> Option<&mut Placement> {
        self.kind.placement_mut()
    }

    /// The placements it holds outermost: its own, or those nested in an intrinsic UiNode's
    /// inputs.
    fn outermost_placements(&self) -> impl Iterator<Item = &Placement> {
        let nested = (self.intrinsic.iter())
            .flat_map(|intrinsic| intrinsic.nested.values())
            .map(|nested| &nested.placement);
        self.kind.placement().into_iter().chain(nested)
    }

    /// As [`Self::outermost_placements`], to edit.
    fn outermost_placements_mut(&mut self) -> impl Iterator<Item = &mut Placement> {
        let nested = (self.intrinsic.iter_mut())
            .flat_map(|intrinsic| intrinsic.nested.values_mut())
            .map(|nested| &mut nested.placement);
        self.kind.placement_mut().into_iter().chain(nested)
    }

    /// As [`UiNodeKind::hash_split`], its default only read by its graph's
    /// interface, and the values set on its placement's compile-time inputs compiled.
    fn hash_split(&self, compiled: &mut impl Hasher, interface_only: &mut impl Hasher) {
        let UiNode {
            kind,
            intrinsic,
            split_inputs,
            input_default,
            enabled,
            filter,
        } = self;
        (self.id(), split_inputs).hash(compiled);
        (enabled, filter).hash(compiled);
        for (input, function) in (intrinsic.iter()).flat_map(|intrinsic| &intrinsic.nested) {
            (input, &function.chosen_output).hash(compiled);
            function.placement.hash_whole(compiled);
        }
        if let Some(placement) = self.placement() {
            placement.hash_values(compiled);
        }
        kind.hash_split(input_default.as_ref(), compiled, interface_only);
    }
}

/// A wire, from an output of a UiNode, or a member of one, to an input of
/// another, or a member of one. `from_output` and `to_input` are the output
/// and the input by `SlotPath`, never by position: an index breaks as soon
/// as the scene gains a pin, silently re-pointing every wire after it
/// (`173-Editor Graph Preview.md`).
#[derive(Debug, Clone)]
pub struct UiConnection {
    pub from: UiNodeIndex,
    pub from_output: SlotPath,
    pub to: UiNodeIndex,
    pub to_input: SlotPath,
    /// The conversion the user chose on it (`slots::plug`'s, its choices
    /// made); `None` for each part's default. One no longer offered - the
    /// types changed - falls back to the default, with a warning.
    pub conversion: Option<Conversion>,
    /// The placements of the scenes its bridge routes it through, by their hop (`slots::Bridge`):
    /// its source wired into the first's input, each one's output into the next's, the last's into
    /// its target, with `conversion`. Empty for a wire plugging as it is. Nested in it: gone with
    /// it.
    pub bridge: BTreeMap<u8, Placement>,
}

impl Hash for UiConnection {
    fn hash<H: Hasher>(&self, compiled: &mut H) {
        let UiConnection {
            from,
            from_output,
            to,
            to_input,
            conversion,
            bridge,
        } = self;
        (from, from_output, to, to_input, conversion).hash(compiled);
        for (hop, step) in bridge {
            hop.hash(compiled);
            step.hash_whole(compiled);
        }
    }
}

impl UiConnection {
    /// The wire from the output `output` of the UiNode at `from` into the input `input` of the
    /// one at `to`, each part of its conversion at its default; an error where a path does not
    /// parse.
    pub fn new(from: UiNodeIndex, output: &str, to: UiNodeIndex, input: &str) -> Result<Self> {
        Ok(UiConnection {
            from,
            from_output: SlotPath::parse(output)?,
            to,
            to_input: SlotPath::parse(input)?,
            conversion: None,
            bridge: BTreeMap::new(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct UiGraph {
    /// The authored scene it is: what keys the values of its UiNodes' inputs
    /// left unwired, with each UiNode's id.
    pub scene: SceneId,
    pub nodes: Vec<UiNode>,
    pub connections: Vec<UiConnection>,
    /// The user's trade of quality for speed over the whole scene: what each UiNode places
    /// renders at the render size times this (times the UiNode's own
    /// [`QualityTrade::resolution_scale`](scene_format::QualityTrade::resolution_scale)), and its image Outputs, and the preview of any of its
    /// UiNodes, are stored at the render size times this, read at full size.
    pub resolution_scale: ResolutionScale,
    /// The scene each library entry its own default functions name resolves to - those its image
    /// Inputs place while nothing is wired into them -, as its project resolves them: what its
    /// Input UiNodes give shown on their own (`plan_placements`), and its scene resolves them
    /// to (`scene_format::Scene::with_owned_entry_copies`). Also the copies of the scenes
    /// its wires' bridges route them through (`slots::BridgeStep::entry`).
    pub owned_entry_copies: BTreeMap<LibraryEntryId, SceneId>,
    /// The renderer a particle scene draws its particles with while it places none of its own
    /// ([`implicit_renderer_id`]); `None` for any other scene.
    pub renderer: Option<Placement>,
}

impl UiGraph {
    /// The graph of `scene`, at its render size's resolution, resolving no default function.
    pub fn new(scene: SceneId, nodes: Vec<UiNode>, connections: Vec<UiConnection>) -> Self {
        Self {
            scene,
            nodes,
            connections,
            resolution_scale: ResolutionScale::ONE,
            owned_entry_copies: BTreeMap::new(),
            renderer: None,
        }
    }

    /// The placements no other holds, each holding those nested in it: those of its UiNodes, or
    /// nested in an intrinsic one's inputs, then those it holds off its canvas - its renderer and
    /// the steps of its wires' bridges.
    pub fn outermost_placements(&self) -> impl Iterator<Item = &Placement> {
        let steps = (self.connections.iter()).flat_map(|wire| wire.bridge.values());
        (self.nodes.iter())
            .flat_map(UiNode::outermost_placements)
            .chain(self.renderer.iter())
            .chain(steps)
    }

    /// As [`Self::outermost_placements`], to edit.
    pub fn outermost_placements_mut(&mut self) -> impl Iterator<Item = &mut Placement> {
        let steps = (self.connections.iter_mut()).flat_map(|wire| wire.bridge.values_mut());
        (self.nodes.iter_mut())
            .flat_map(UiNode::outermost_placements_mut)
            .chain(self.renderer.iter_mut())
            .chain(steps)
    }
}

#[cfg(test)]
impl UiGraph {
    /// The graph of `scene` holding a UiNode of each of `kinds`, the n-th of
    /// id `0:n`, a placement labelled "node n", unwired.
    pub(crate) fn of_kinds(scene: SceneId, kinds: Vec<StoredKind>) -> Self {
        UiGraph::new(
            scene,
            (kinds.into_iter().zip(1..))
                .map(|(kind, counter)| {
                    UiNode::new(NodeId::new(0, counter), format!("node {counter}"), kind)
                })
                .collect(),
            Vec::new(),
        )
    }
}

impl UiGraph {
    /// What of it its compiled executable depends on, for one session: a change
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
            resolution_scale,
            owned_entry_copies,
            renderer,
        } = self;
        split_hashes(|compiled, interface_only| {
            (scene, connections, resolution_scale).hash(compiled);
            if let Some(renderer) = renderer {
                renderer.hash_whole(compiled);
            }
            // What its scene resolves them to: the UiNodes placing it place them.
            owned_entry_copies.hash(interface_only);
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
pub(crate) enum InputsFrom {
    /// The graph's parameters, by input id: a graph placed in another.
    Parameters(BTreeMap<SlotId, OutputPin<TypedAtConstruction>>),
    /// Their defaults: a graph shown on its own.
    Defaults,
}

/// The `HirGraph` of `ui_graph` as a scene of `interface` (its `graph_interface`), compiled for
/// `bound`: a parameter per input of `interface`, in order, read by its Input UiNode; an output
/// per output, what is wired into its Output UiNode. UiNodes no output depends on are ignored
/// rather than compiled and discarded. A user error for a graph with no Output UiNode, or one with
/// nothing wired into it. Built as [`compiler::OutputsAs::FunctionOf`] some of its inputs, those
/// have no parameter: their Input UiNodes give the identity of each, and its one Output returns
/// the function of them its UiNodes compute.
///
/// Each UiNode calls its scene, which compiles with the graph, the first time
/// a compile reaches it, and once for every compile against the same
/// `scenes`. Input pins the user left unwired are filled in here: image pins
/// transparent, value pins with a read of their entry of the value store,
/// which the user can then drive.
/// Also what each UiNode's scene loaded differently from what it asked for.
/// Every error and warning of a UiNode, here or in the compile, carries the
/// UiNode's `AuthoredId`, for a UI to point at it.
pub fn build_scene_graph(
    ui_graph: &UiGraph,
    scenes: &Scenes,
    interface: &Interface,
    bound: &BoundSlots,
) -> Result<(HirGraph, Vec<Error>)> {
    let mut graph = HirGraph::new();
    let arguments = bound.outputs.arguments();
    // Its inherited roles too, before any UiNode is lowered, in the interface's order: what a
    // call passes them by. An argument has none: the function its graph returns takes it.
    let declared: Vec<&InputSlot> = (interface.inputs.iter())
        .filter(|input| !bound.outputs.is_argument(&input.contract.id))
        .collect();
    let (mut parameters, _) =
        graph.declare_parameters_by_id(declared.iter().copied(), &bound.types)?;
    // Its Input UiNode gives an argument as the identity of it, a function of every argument -
    // the point its readers are evaluated at - which the UiNodes reading it lift, making what they
    // compute a function of the arguments, up to the Output returning it.
    if !arguments.is_empty() {
        let function_parameters = interface.parameters_of(arguments, bound.types.dimension())?;
        let point = (arguments.iter().zip(function_parameters.value_types()))
            .map(|(argument, parameter)| {
                let encoding = value_encoding(&LeafType::single(*parameter))?;
                Ok((argument.clone(), encoding.into()))
            })
            .collect::<Result<Vec<_>>>()?;
        for argument in arguments {
            let identity = HirValueFunction::identity(&point, argument)?;
            parameters.insert(argument.clone(), graph.add_node(identity).into_output_pin());
        }
    }
    let outputs: BTreeMap<&SlotId, (UiNodeIndex, &OutputDeclaration)> = ui_graph
        .output_nodes()
        .map(|(index, output)| (&output.id, (index, output)))
        .collect();
    if outputs.is_empty() {
        return Err(user_error!("the scene has no Output node")
            .fix("add an Output node, and wire what the scene makes into it"));
    }
    let wanted: Vec<UiNodeIndex> = outputs.values().map(|(index, _)| *index).collect();
    let mut lowering = SceneLowering::new(
        ui_graph,
        scenes,
        AuthoredSceneKind::Graph,
        Vec::new(),
        InputsFrom::Parameters(parameters),
    );
    lowering.interface = Some(interface);
    let warnings = lowering.lower(&mut graph, &wanted)?;
    for output in &interface.outputs {
        let (index, declaration) =
            outputs.get(&output.contract.id).with_internal_context(|| {
                format!("no Output node declares '{}'", output.contract.id)
            })?;
        let producer = (lowering.built(*index))
            .internal_context("an Output node was not built")?
            .output_pin()?;
        verify_shows_its_declared_value_type(declaration, output, &bound.types, &producer)?;
        graph.add_output(output.contract.id.as_str(), producer);
    }
    verify_reads_only_declared_roles(&graph, interface)?;
    Ok((graph, warnings))
}

/// Errs, as our bug, when the image Output UiNode declaring `declaration`
/// shows another colour ValueType, `producer` wired into it, than the output
/// `output` of its graph's interface declares at a placement binding
/// `bound_types` (`graph_interface`'s prediction missed it): its caller
/// would tonemap a `Color`, or show `Radiance` untonemapped.
fn verify_shows_its_declared_value_type(
    declaration: &OutputDeclaration,
    output: &OutputSlot,
    bound_types: &BoundTypes,
    producer: &OutputPin<TypedAtConstruction>,
) -> Result<()> {
    let Some(shown) = declaration.shown_value_type(producer.pin_type().as_data_slot().cloned())
    else {
        return Ok(());
    };
    let declared = output.contract.bound_type(bound_types)?;
    match declared.as_leaf().map(LeafType::value_type) {
        Some(value_type) if *value_type == shown => Ok(()),
        _ => Err(internal_error!(
            "the output '{}' is declared a {declared}, but shows an image of {shown:?}",
            output.contract.id
        )),
    }
}

/// Errs, as our bug, when lowering an authored scene read an inherited role its
/// `interface` does not list (`graph_interface`'s prediction missed it): the
/// calls placing it would pass one argument fewer than its function takes.
pub(crate) fn verify_reads_only_declared_roles(
    graph: &HirGraph,
    interface: &Interface,
) -> Result<()> {
    let declared: Vec<&InheritedRole> = interface
        .inputs
        .iter()
        .filter_map(|input| input.contract.role.as_ref().and_then(Role::inherited))
        .collect();
    if let Some(role) = graph.role_parameters().into_iter().find(|role| {
        // A declared audio role asks for the window its readers read at least.
        !declared.iter().any(|declared| {
            declared.is_same_role_as(role) && declared.merged_with(role) == **declared
        })
    }) {
        return Err(internal_error!(
            "the scene reads the inherited input '{}', which its interface does not declare as it reads it",
            role.slot_id()
        ));
    }
    Ok(())
}

/// The `HirGraph` showing what the UiNode `previewed` of `ui_graph` gives,
/// its Input UiNodes at their defaults: the graph shown on its own. Only
/// what `previewed` depends on is built: its first image output is what the
/// graph outputs, or its first output when it has no image. As [`build_scene_graph`] otherwise.
pub fn build_preview_graph(
    ui_graph: &UiGraph,
    previewed: UiNodeIndex,
    scenes: &Scenes,
) -> Result<(HirGraph, Vec<Error>)> {
    let mut graph = HirGraph::new();
    let mut lowering = SceneLowering::new(
        ui_graph,
        scenes,
        AuthoredSceneKind::Graph,
        Vec::new(),
        InputsFrom::Defaults,
    );
    lowering.previewed = Some(previewed);
    let warnings = lowering.lower(&mut graph, &[previewed])?;
    // TODO(Editor) the output shown picked among the previewed UiNode's, as
    // the Preview tab picks among a scene's Output UiNodes.
    let outputs =
        (lowering.built(previewed)).internal_context("the previewed node was not built")?;
    let (_, output) = (outputs.iter())
        .find(|(_, output)| {
            (output.pin_type().slot_type().as_ref())
                .is_some_and(SlotType::is_function_of_a_position_2d)
        })
        .or_else(|| outputs.iter().next())
        .internal_context("the previewed node has no output")?;
    // Shown at full size, as an image Output gives it: stored at the scene's resolution scale.
    let output = match lowering.scene_render_size {
        Some(size) => output_stored_at(&mut graph, output, size)?,
        None => output.clone(),
    };
    graph.set_output(output);
    Ok((graph, warnings))
}

/// The `HirGraph` showing the scene `scene` of `scenes` whole, as a fresh placement of it shows it:
/// its inputs at their defaults, its image out ([`Interface::shown_image_output`]). What previews a
/// scene with no Output UiNode of its own (a Switcher), and what a thumbnail shows.
pub fn build_scene_preview_graph(
    scene: SceneId,
    scenes: &Scenes,
) -> Result<(HirGraph, Vec<Error>)> {
    let interface = scenes.get(scene)?.interface().ready_or_error()?;
    let output = (interface.shown_image_output())
        .map(|output| SlotPath::of_slot(output.contract.id.clone()))
        .with_internal_context(|| {
            format!("showing the scene {scene} whole, which shows no image")
        })?;
    // Held by no scene: what its inputs left unwired read is keyed under its own scene, by an id
    // none of that scene's placements has, so each reads its default.
    let placement = Placement::new(
        ScenePlacementId::new(0, 0).derived(&format!("showing {scene} whole")),
        scenes.get(scene)?.name(),
        Placed::Scene(scene, PlacedAs::Scene),
        CompileTimeValues::new(),
    );
    // As a node graph places it.
    let host = HostScene {
        scene,
        resolution_scale: ResolutionScale::ONE,
        kind: AuthoredSceneKind::Graph,
    };
    let mut graph = HirGraph::new();
    let mut lowering = SceneLowering::held_in(host, scenes);
    let (shown, warnings) = lowering.place_off_canvas_reading(
        &mut graph,
        &placement,
        (&output, &output),
        BTreeMap::new(),
    )?;
    graph.set_output(shown);
    Ok((graph, warnings))
}

/// The pins of a UiNode of `kind`: those of the scene it places, or its own.
pub(crate) fn interface_of<'a>(
    kind: &UiNodeKind,
    scenes: &'a Scenes,
) -> Result<Cow<'a, Interface>> {
    // A rule's is the Brick of the entry holding it, as a scene: its inputs read by its code.
    match kind.placed_entry() {
        Some(scene) => Ok(Cow::Borrowed(
            scenes.get(scene)?.interface().ready_or_error()?.as_ref(),
        )),
        None => Ok(Cow::Owned(kind.own_interface().internal_context(
            "a node placing no scene has pins of its own",
        )??)),
    }
}

/// What adds the UiNode to an error: its label, and its id, which locates it.
pub(crate) fn at_node(node: &UiNode) -> impl Fn(Error) -> Error + '_ {
    move |error: Error| {
        error
            .context(format!("the node '{}'", node.label()))
            .attach(node.id().as_authored())
    }
}

pub(crate) fn node_at(ui_graph: &UiGraph, index: UiNodeIndex) -> Result<&UiNode> {
    ui_graph
        .nodes
        .get(index.0)
        .with_internal_context(|| format!("no node at index {}", index.0))
}

/// The UiNodes `wanted` depend on, dependency-first (a post-order walk up
/// the wires). Errors on a cycle, which a `HirGraph` cannot express.
pub(crate) fn upstream_of(ui_graph: &UiGraph, wanted: &[UiNodeIndex]) -> Result<Vec<UiNodeIndex>> {
    let (order, cycle_at) = utils::producers_first(wanted.iter().copied(), |index| {
        (ui_graph.connections.iter())
            .filter(|wire| wire.to == index)
            .map(|wire| wire.from)
            .collect()
    });
    if let Some(index) = cycle_at {
        let name = node_at(ui_graph, index).map_or(Cow::Borrowed("?"), UiNode::label);
        return Err(
            user_error!("the nodes form a cycle, passing through '{name}'")
                .fix("remove one of the wires in the loop"),
        );
    }
    Ok(order)
}
