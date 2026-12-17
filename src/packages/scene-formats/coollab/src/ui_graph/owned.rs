//! What a graph places itself, none of it a UiNode: each function an input left unwired places -
//! its default, the functions nested in it, or the scene the user picks in its place -, nested in
//! the placement holding the input ([`scene_format::ScenePlacement::nested`]), the renderer a
//! particle scene placing none draws with ([`UiGraph::renderer`]), and the scenes a wire's bridge
//! routes it through, nested in the wire ([`UiConnection::bridge`]). One pure planner,
//! [`plan_placements`], says which a graph should hold and the tables each of its placements
//! holds as placed: what the editor keeps its document converged to after each command, and what
//! [`place_planned`] does to a [`UiGraph`] built without an editor. See
//! `333-Function Inputs and Owned Picks.md` and `370-Scene Placements.md`.

use super::bridges::declared_bridged_wires;
use super::{
    BridgedWire, HeldBy, Producer, UiConnection, UiGraph, UiNode, UiNodeIndex, WireInto,
    bridge_step_id, bridge_step_pins,
};
use crate::default_function::places_a_function;
use crate::ui_graph::NodeId;
use crate::{
    CompileTimeValues, LayerFunctionInput, NestedUiPlacement, PlacedAs, Placement, UiNodeKind,
    default_function_input, layer_function_inputs,
};
use scene_format::{InterfaceState, Placed, Scene, SceneId, ScenePlacementId, Scenes};
use slots::{
    DefaultFunction, Dimension, InputSlot, Interface, LibraryEntryId, PassableScene, SlotId,
    SlotPath, TableRows, UserWires,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use table::AuthoredTable;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// What [`plan_placements`] reads of a graph: the editor's document, or a [`UiGraph`].
pub trait PlacementsView {
    /// The values its placements set on their inputs.
    type Values;

    /// What holds inputs in it: a graph's UiNodes and those it holds off its canvas, a Switcher's
    /// clips and layers, and the placements nested in them.
    fn holders(&self) -> Vec<ViewedHolder<'_, Self::Values>>;

    /// The UiNode wired into the input `input` of `node`, or the placement nested in it.
    fn wired_into(&self, node: Producer, input: &SlotId) -> Option<Producer>;

    /// Whether `node` holds a table for its input `slot`.
    fn holds_table(&self, node: Producer, slot: &SlotPath) -> bool;

    /// Whether the input `input` of `node` is an argument of the function every wire out of it
    /// passes it as: what reads it passes that input, so nothing is placed into it.
    fn is_function_argument(&self, node: Producer, input: &SlotId) -> bool;

    /// Whether the interface of `node` - what [`Self::is_function_argument`] reads its inputs
    /// by - is known: nothing is placed into one before it is, a rule still reflecting, or
    /// failing.
    fn is_interface_ready(&self, node: Producer) -> bool;

    /// Its wires plugging through a bridge, the scenes in `scenes`.
    fn bridged_wires(&self, scenes: &Scenes) -> Vec<BridgedWire>;
}

/// What [`plan_placements`] reads of a UiNode, or of a placement: nested in another, or held
/// apart ([`HeldBy`]).
pub struct ViewedHolder<'a, A> {
    pub id: Producer,
    pub kind: ViewedKind<'a, A>,
    pub at: ViewedAt<'a>,
    pub enabled: bool,
}

/// What a UiNode or a placement the planner reads is.
pub enum ViewedKind<'a, A> {
    /// A canvas UiNode: placing a scene, or intrinsic to its scene.
    UiNode(&'a UiNodeKind<A>),
    /// A placement off the canvas.
    Placement(&'a Placement<A>),
    /// A Switcher's layer, holding its transition and its blend ([`layer_function_inputs`]).
    Layer,
}

/// Where a UiNode or a placement the planner reads is.
pub enum ViewedAt<'a> {
    /// On the canvas: a UiNode.
    Canvas,
    /// In a Switcher's grid: a clip, a layer.
    Grid,
    /// Held off the canvas and off any input.
    Held(HeldBy),
    /// Nested in the input `input` of `holder` - a UiNode, or a placement - as the function
    /// placed there.
    Nested { holder: Producer, input: &'a SlotId },
}

impl<'a, A> ViewedKind<'a, A> {
    /// The placement it is, or its UiNode's; `None` for a UiNode intrinsic to its scene.
    pub fn placement(&self) -> Option<&'a Placement<A>> {
        match *self {
            ViewedKind::UiNode(kind) => kind.placement(),
            ViewedKind::Placement(placement) => Some(placement),
            ViewedKind::Layer => None,
        }
    }

    /// The scene it places as a scene; `None` for a rule, and for what places none.
    fn scene(&self) -> Option<SceneId> {
        self.placement()?.placed.scene()
    }

    /// The entry it places, a scene's or a rule's; `None` for what places none.
    fn placed_entry(&self) -> Option<SceneId> {
        self.placement()?.placed.placed_entry()
    }
}

impl<A> ViewedHolder<'_, A> {
    /// The value its holder's default function sets on its input `input`, if any.
    fn value_set_by_owner(&self, input: &SlotId) -> Option<&serde_json::Value> {
        (self.kind.placement()).and_then(|placement| placement.values_set_by_owner.get(input))
    }
}

/// The renderer a particle scene placing none of its own draws its particles with: the scene
/// holding the graph, and the project's copy of the renderer.
#[derive(Clone, Copy, Debug)]
pub struct ImplicitRenderer {
    pub particle_scene: SceneId,
    pub renderer: SceneId,
}

/// What a graph should hold of what it places itself, against what it holds
/// ([`plan_placements`]).
#[derive(Debug, Default)]
pub struct PlacementPlan {
    /// The placements to remove: those nested in an input whose holder is gone or no longer reads
    /// them, the renderer while the scene places one of its own, the steps of a wire's bridge
    /// that no longer routes it, those whose scene is gone, and every one nested in them.
    pub removed: Vec<Producer>,
    /// The placements to hold apart: the renderer, the steps of a wire's bridge.
    pub held: Vec<HeldToPlace>,
    /// The placements to nest, each in the input of the placement it names - a UiNode's, or one
    /// nested before it.
    pub nested: Vec<(Producer, SlotId, NestedToPlace)>,
    /// The tables to add for Table inputs of its UiNodes holding none, as placed ([`placed_table`]).
    pub tables: Vec<(Producer, SlotPath, AuthoredTable)>,
    /// Why a UiNode's defaults cannot be placed (one placing itself, or setting an input its
    /// function has not), by the UiNode: its inputs then stay unfed, for the compile to say so.
    pub errors: Vec<(Producer, Error)>,
}

impl PlacementPlan {
    /// Whether it changes nothing.
    pub fn changes_nothing(&self) -> bool {
        self.removed.is_empty()
            && self.held.is_empty()
            && self.nested.is_empty()
            && self.tables.is_empty()
    }
}

/// A placement to hold apart ([`PlacementPlan::held`]).
#[derive(Debug, Clone, PartialEq)]
pub struct HeldToPlace {
    pub id: ScenePlacementId,
    pub name: String,
    pub scene: SceneId,
    pub held_by: HeldBy,
}

impl HeldToPlace {
    /// It, as a placement of a UiGraph.
    pub fn to_placement(&self) -> Placement {
        Placement::new(
            self.id,
            self.name.clone(),
            Placed::Scene(self.scene, PlacedAs::Scene),
            CompileTimeValues::new(),
        )
    }
}

/// A placement to nest in an input of another ([`PlacementPlan::nested`]).
#[derive(Debug, Clone, PartialEq)]
pub struct NestedToPlace {
    pub id: ScenePlacementId,
    pub name: String,
    pub scene: SceneId,
    /// The values its holder's default function sets on its inputs.
    pub values_set_by_owner: BTreeMap<SlotId, serde_json::Value>,
    /// Its output feeding the input.
    pub output: SlotId,
}

impl NestedToPlace {
    /// It, as a placement nested in a UiGraph.
    pub fn to_nested(&self) -> NestedUiPlacement {
        let mut placement = Placement::new(
            self.id,
            self.name.clone(),
            Placed::Scene(self.scene, PlacedAs::Scene),
            CompileTimeValues::new(),
        );
        placement.values_set_by_owner = self.values_set_by_owner.clone();
        NestedUiPlacement {
            output: self.output.clone(),
            placement,
        }
    }
}

/// A function to place into the input `input`, nested in the placement holding it.
#[derive(Debug, Clone, PartialEq)]
pub struct DefaultToPlace {
    pub input: SlotId,
    pub scene: SceneId,
    /// The output it is wired from into `input`.
    pub output: SlotId,
    /// The values its default sets on its inputs ([`Placement::values_set_by_owner`]).
    pub values: BTreeMap<SlotId, serde_json::Value>,
    /// The functions placed into its own inputs, each owned by it.
    pub nested: Vec<DefaultToPlace>,
}

/// What `graph` should hold of what it places itself: first each placement to remove, with those
/// nested in it, then, on the graph without them, the
/// defaults nested in each input of a placement of a scene or a rule nothing feeds
/// ([`defaults_to_place`]), and of an Input UiNode of an image -
/// what it gives shown on its own, the copies its graph's scene resolves them to
/// (`owned_entry_copies`, `UiGraph::owned_entry_copies`) -, and with `implicit` the
/// renderer of a particle scene placing none, with its own defaults; and the table each Table
/// input holding none holds as placed. A UiNode whose interface is not ready yet gets its own once
/// it is; one whose defaults cannot be placed (an Input of a Bundle) is in its errors, the others
/// planned. Applied, a second plan of the same graph changes nothing.
// TODO(Performance) plans the whole graph after every command; scope it to the UiNodes a command
// changed once projects grow enough to measure it.
pub fn plan_placements(
    graph: &impl PlacementsView,
    owned_entry_copies: &BTreeMap<LibraryEntryId, SceneId>,
    scenes: &Scenes,
    implicit: Option<ImplicitRenderer>,
) -> Result<PlacementPlan> {
    let holders = graph.holders();
    let mut plan = PlacementPlan::default();
    let (bridge_steps, bridge_errors) = bridge_steps(graph, owned_entry_copies, scenes);
    plan.errors
        .extend((bridge_errors.into_iter()).map(|(node, error)| (Producer::UiNode(node), error)));
    let has_renderer = places_a_renderer(graph, scenes);
    let implicit_id =
        implicit.map(|implicit| Producer::Placement(implicit_renderer_id(implicit.particle_scene)));
    let is_orphan = |node: &ViewedHolder<_>| {
        let scene_gone = (node.kind.scene()).is_some_and(|scene| scenes.name(scene).is_none());
        match &node.at {
            ViewedAt::Canvas | ViewedAt::Grid => false,
            ViewedAt::Nested { holder, input } => {
                scene_gone
                    || graph.wired_into(*holder, input) != Some(node.id)
                    || graph.is_function_argument(*holder, input)
            }
            ViewedAt::Held(HeldBy::Renderer) => {
                scene_gone
                    || has_renderer
                    || implicit_id != Some(node.id)
                    || node.kind.scene() != implicit.map(|implicit| implicit.renderer)
            }
            // Its id derives from its wire's target, its hop and its scene, so it stays only
            // while the planned step of that id is held at the same place.
            ViewedAt::Held(held_by @ HeldBy::BridgeStep { .. }) => {
                scene_gone
                    || match node.id {
                        Producer::Placement(id) => {
                            (bridge_steps.get(&id)).is_none_or(|step| *held_by != step.held_by)
                        }
                        Producer::UiNode(_) | Producer::Layer(_) => true,
                    }
            }
        }
    };
    let mut nested_by: BTreeMap<Producer, Vec<Producer>> = BTreeMap::new();
    for node in &holders {
        if let ViewedAt::Nested { holder, .. } = node.at {
            nested_by.entry(holder).or_default().push(node.id);
        }
    }
    let mut removed = BTreeSet::new();
    let mut to_remove: Vec<Producer> = (holders.iter())
        .filter(|node| is_orphan(node))
        .map(|node| node.id)
        .collect();
    while let Some(id) = to_remove.pop() {
        if removed.insert(id) {
            to_remove.extend(nested_by.get(&id).into_iter().flatten());
        }
    }
    plan.removed = removed.iter().copied().collect();
    let kept = || (holders.iter()).filter(|node| !removed.contains(&node.id));

    if let Some(implicit) = implicit
        && !has_renderer
        && !kept().any(|node| matches!(node.at, ViewedAt::Held(HeldBy::Renderer)))
    {
        let id = implicit_renderer_id(implicit.particle_scene);
        let scene = scenes.get(implicit.renderer)?;
        plan.held.push(HeldToPlace {
            id,
            name: scene.name().to_owned(),
            scene: implicit.renderer,
            held_by: HeldBy::Renderer,
        });
        let id = Producer::Placement(id);
        match defaults_to_place(scenes, implicit.renderer, |_| false) {
            Ok(defaults) => push_owned_tree(&mut plan, scenes, id, &defaults)?,
            Err(error) => plan.errors.push((id, error)),
        }
    }
    let kept_ids: BTreeSet<Producer> = kept().map(|node| node.id).collect();
    for step in bridge_steps.values() {
        if kept_ids.contains(&Producer::Placement(step.id)) {
            continue;
        }
        plan.held.push(HeldToPlace {
            id: step.id,
            name: scenes.get(step.scene)?.name().to_owned(),
            scene: step.scene,
            held_by: step.held_by.clone(),
        });
        let is_routed = |input: &SlotId| *input == step.routed_input;
        let id = Producer::Placement(step.id);
        match defaults_to_place(scenes, step.scene, is_routed) {
            Ok(defaults) => push_owned_tree(&mut plan, scenes, id, &defaults)?,
            Err(error) => plan.errors.push((id, error)),
        }
    }
    for node in kept() {
        // Its defaults wait for what tells which of their inputs it passes arguments
        // (`373-Rule Function Inputs.md`).
        if !graph.is_interface_ready(node.id) {
            continue;
        }
        // A step of a wire's bridge takes the wire into the input its bridge routes it into.
        let routed_input = match node.id {
            Producer::Placement(id) => bridge_steps.get(&id).map(|step| &step.routed_input),
            Producer::UiNode(_) | Producer::Layer(_) => None,
        };
        let passed_by_layer = passed_by_layer(&node, scenes);
        let is_fed = |input: &SlotId| {
            routed_input == Some(input)
                || passed_by_layer.contains(input)
                || node.value_set_by_owner(input).is_some()
                || graph.is_function_argument(node.id, input)
                || (graph.wired_into(node.id, input)).is_some_and(|from| !removed.contains(&from))
        };
        if let ViewedKind::UiNode(UiNodeKind::Input(input)) = node.kind {
            let defaults = input.own_interface().and_then(|own| {
                let holder = Holder {
                    name: &input.label,
                    interface: &own,
                    resolved: owned_entry_copies,
                };
                defaults_of(scenes, holder, None, &is_fed, &mut Vec::new())
            });
            match defaults {
                Ok(defaults) => push_owned_tree(&mut plan, scenes, node.id, &defaults)?,
                Err(error) => plan.errors.push((node.id, error)),
            }
            continue;
        }
        if let ViewedKind::Layer = node.kind {
            match layer_defaults(scenes, owned_entry_copies, &is_fed) {
                Ok(defaults) => push_owned_tree(&mut plan, scenes, node.id, &defaults)?,
                Err(error) => plan.errors.push((node.id, error)),
            }
            continue;
        }
        let Some(entry) = node.kind.placed_entry() else {
            continue;
        };
        let Some(interface) = scenes.interface(entry) else {
            continue;
        };
        match defaults_to_place(scenes, entry, is_fed) {
            Ok(defaults) => push_owned_tree(&mut plan, scenes, node.id, &defaults)?,
            Err(error) => plan.errors.push((node.id, error)),
        }
        for input in interface.positional_inputs() {
            let slot = SlotPath::of_slot(input.contract.id.clone());
            if graph.holds_table(node.id, &slot) {
                continue;
            }
            let set = node.value_set_by_owner(&input.contract.id);
            if let Some(table) = placed_table(input, set).with_context(|| at(node.id))? {
                plan.tables.push((node.id, slot, table));
            }
        }
    }
    let no_values = BTreeMap::new();
    let placed =
        (plan.held.iter()).map(|held| (Producer::Placement(held.id), held.scene, &no_values));
    let nested = (plan.nested.iter()).map(|(_, _, nested)| {
        let id = Producer::Placement(nested.id);
        (id, nested.scene, &nested.values_set_by_owner)
    });
    let placed_tables = (placed.chain(nested))
        .map(|(id, scene, values_set_by_owner)| {
            let interface = scenes.get(scene)?.interface().ready_or_error()?;
            let mut tables = Vec::new();
            for input in interface.positional_inputs() {
                let set = values_set_by_owner.get(&input.contract.id);
                if let Some(table) = placed_table(input, set).with_context(|| at(id))? {
                    let slot = SlotPath::of_slot(input.contract.id.clone());
                    tables.push((id, slot, table));
                }
            }
            Ok(tables)
        })
        .collect::<Result<Vec<_>>>()?;
    plan.tables.extend(placed_tables.into_iter().flatten());
    Ok(plan)
}

fn at(node: Producer) -> String {
    node.to_string()
}

/// A placement of a scene a wire's bridge routes it through ([`HeldBy::BridgeStep`]).
struct PlannedBridgeStep {
    id: ScenePlacementId,
    scene: SceneId,
    held_by: HeldBy,
    /// Its input the wire is routed into.
    routed_input: SlotId,
}

/// The placements the bridged wires of `graph` route through, by id, each scene the copy `copies` holds of its
/// entry, and the errors of the wires whose scenes are no bridge's, by their target. A bridge is
/// placed whole or not at all: one whose entry the project holds no copy of yet, or whose copy is
/// still loading, is left out - its wire unrouted, for the compile to say so.
fn bridge_steps(
    graph: &impl PlacementsView,
    copies: &BTreeMap<LibraryEntryId, SceneId>,
    scenes: &Scenes,
) -> (
    BTreeMap<ScenePlacementId, PlannedBridgeStep>,
    Vec<(NodeId, Error)>,
) {
    let (mut steps, mut errors) = (BTreeMap::new(), Vec::new());
    for wire in graph.bridged_wires(scenes) {
        let placed = (0..).zip(wire.bridge.steps()).map(|(hop, step)| {
            let Some(&scene) = copies.get(&step.entry()) else {
                return Ok(None);
            };
            let Some(interface) = scenes.interface(scene) else {
                return Ok(None);
            };
            let (routed_input, _) = bridge_step_pins(interface)?;
            Ok(Some(PlannedBridgeStep {
                id: bridge_step_id(wire.node, &wire.input, hop, scene),
                scene,
                held_by: HeldBy::BridgeStep {
                    wire: WireInto {
                        node: wire.node,
                        input: wire.input.clone(),
                    },
                    hop,
                },
                routed_input,
            }))
        });
        match placed.collect::<Result<Option<Vec<_>>>>() {
            Ok(Some(placed)) => steps.extend(placed.into_iter().map(|step| (step.id, step))),
            Ok(None) => {}
            Err(error) => errors.push((wire.node, error)),
        }
    }
    (steps, errors)
}

/// Whether the particle scene of `graph` places a renderer of its own, drawing its particles: else
/// it draws with its implicit one ([`ImplicitRenderer`]).
pub fn places_a_renderer(graph: &impl PlacementsView, scenes: &Scenes) -> bool {
    (graph.holders().iter())
        .any(|node| matches!(node.at, ViewedAt::Canvas) && is_renderer(graph, node, scenes))
}

/// Whether `node` of `graph` is a renderer drawing the particles of the scene holding it: one
/// enabled, placing a scene with a Table of particles nothing is wired into.
fn is_renderer<G: PlacementsView>(
    graph: &G,
    node: &ViewedHolder<G::Values>,
    scenes: &Scenes,
) -> bool {
    let Some(Placed::Scene(scene, placed_as)) = node.kind.placement().map(|it| &it.placed) else {
        return false;
    };
    let table = (scenes.interface(*scene)).and_then(|it| it.rendered_table_input());
    node.enabled
        && *placed_as == PlacedAs::Scene
        && table.is_some_and(|table| graph.wired_into(node.id, &table.contract.id).is_none())
}

/// The id of the renderer the particle scene `scene` draws with while it places none: derived,
/// so two peers placing it make one.
pub fn implicit_renderer_id(scene: SceneId) -> ScenePlacementId {
    ScenePlacementId::new(0, 0).derived(&format!("the implicit renderer of {scene}"))
}

/// The id of the placement of `scene` nested in the input `input` of `owner`: derived, so two
/// peers placing it make one.
pub fn owned_id(owner: Producer, input: &SlotId, scene: SceneId) -> ScenePlacementId {
    ScenePlacementId::from_authored(owner.as_authored().derived(&format!("{input}/{scene}")))
}

/// Onto `plan`, each of `defaults` nested in `owner`, then those nested in it.
fn push_owned_tree(
    plan: &mut PlacementPlan,
    scenes: &Scenes,
    owner: Producer,
    defaults: &[DefaultToPlace],
) -> Result<()> {
    for default in defaults {
        let id = owned_id(owner, &default.input, default.scene);
        let nested = NestedToPlace {
            id,
            name: scenes.get(default.scene)?.name().to_owned(),
            scene: default.scene,
            values_set_by_owner: default.values.clone(),
            output: default.output.clone(),
        };
        plan.nested.push((owner, default.input.clone(), nested));
        push_owned_tree(plan, scenes, Producer::Placement(id), &default.nested)?;
    }
    Ok(())
}

/// What a UiNode placing the scene `holder` places into each of its inputs that `is_fed` says
/// nothing feeds - no wire, nor placement nested in it, nor value its holder sets, nor argument of
/// the function it is passed as - and that places a function ([`places_a_function`]): its default
/// function, nested defaults included, but for the inputs the input it feeds passes, each entry
/// the scene its holder resolved it to ([`Scene::owned_entry_copy`]). An input no function
/// stands in for, or whose default the project holds no copy of, is left out, for the compile to
/// say so. A user error where a default sets an input its function has not, places itself, sets a
/// function on an input placing none, or gives nothing to feed an input with.
pub fn defaults_to_place(
    scenes: &Scenes,
    holder: SceneId,
    is_fed: impl Fn(&SlotId) -> bool,
) -> Result<Vec<DefaultToPlace>> {
    let holder = Holder::of_scene(scenes.get(holder)?)?;
    defaults_of(scenes, holder, None, &is_fed, &mut Vec::new())
}

/// What a Switcher's layer places into each of its inputs taking a scene that `is_fed` says
/// nothing feeds: its default ([`layer_function_inputs`]), from its output playing the part the
/// layer reads, with what its own inputs the layer does not feed place, each entry the scene
/// `resolved` - its Switcher's copies - resolves it to. One it holds no copy of, the library
/// still loading, is left out: the Switcher says so until it is placed.
fn layer_defaults(
    scenes: &Scenes,
    resolved: &BTreeMap<LibraryEntryId, SceneId>,
    is_fed: &dyn Fn(&SlotId) -> bool,
) -> Result<Vec<DefaultToPlace>> {
    let mut placed = Vec::new();
    for function in layer_function_inputs() {
        if is_fed(&function.id) {
            continue;
        }
        let Some(&default) = resolved.get(&function.default.entry) else {
            continue;
        };
        let scene = scenes.get(default)?;
        // Placed once it is known, as a UiNode's defaults wait for its interface.
        if matches!(scene.interface(), InterfaceState::Pending) {
            continue;
        }
        let interface = scene.interface().ready_or_error()?;
        let output = (interface.output_playing(function.output)).ok_or_else(|| {
            user_error!(
                "'{}', the default of a layer's '{}', has no output playing {}",
                scene.name(),
                function.id,
                function.output
            )
            .fix("give it an output playing that part")
        })?;
        let passed = passed_by(&function, interface);
        let nested = defaults_of(
            scenes,
            Holder::of_scene(scene)?,
            Some((&function.default, resolved)),
            &|input: &SlotId| passed.contains(input),
            &mut vec![default],
        )?;
        let values = (function.default.values())
            .map(|(input, value)| (input.clone(), value.clone()))
            .collect();
        placed.push(DefaultToPlace {
            input: function.id.clone(),
            scene: default,
            output: output.contract.id.clone(),
            values,
            nested,
        });
    }
    Ok(placed)
}

/// The inputs of `node`, nested in a layer's transition or blend, that the layer feeds; none for
/// anything else.
fn passed_by_layer<A>(node: &ViewedHolder<A>, scenes: &Scenes) -> Vec<SlotId> {
    let ViewedAt::Nested {
        holder: Producer::Layer(_),
        input,
    } = node.at
    else {
        return Vec::new();
    };
    let function = layer_function_inputs()
        .into_iter()
        .find(|function| function.id == *input);
    let interface = (node.kind.scene()).and_then(|scene| scenes.interface(scene));
    match (function, interface) {
        (Some(function), Some(interface)) => passed_by(&function, interface),
        _ => Vec::new(),
    }
}

/// The inputs of a scene of `interface` placed in a layer's `function` that the layer feeds
/// ([`LayerFunctionInput::passed`]).
fn passed_by(function: &LayerFunctionInput, interface: &Interface) -> Vec<SlotId> {
    (function.passed.iter())
        .filter_map(|part| Some(interface.input_playing(*part)?.contract.id.clone()))
        .collect()
}

/// What holds the inputs whose defaults are placed: a scene, or an Input UiNode of an image.
#[derive(Clone, Copy)]
struct Holder<'a> {
    name: &'a str,
    interface: &'a Interface,
    /// The scene each library entry its default functions name resolves to.
    resolved: &'a BTreeMap<LibraryEntryId, SceneId>,
}

impl<'a> Holder<'a> {
    fn of_scene(scene: &'a Scene) -> Result<Self> {
        Ok(Self {
            name: scene.name(),
            interface: scene.interface().ready_or_error()?,
            resolved: scene.owned_entry_copies(),
        })
    }
}

/// [`defaults_to_place`] of `holder`, the functions `set` sets - with the scenes their entries
/// resolve to - placed in place of its own defaults. `placing` are the defaults being placed, the
/// outermost first.
fn defaults_of(
    scenes: &Scenes,
    holder: Holder,
    set: Option<(&DefaultFunction, &BTreeMap<LibraryEntryId, SceneId>)>,
    is_fed: &dyn Fn(&SlotId) -> bool,
    placing: &mut Vec<SceneId>,
) -> Result<Vec<DefaultToPlace>> {
    let interface = holder.interface;
    let mut placed = Vec::new();
    for slot in &interface.inputs {
        let id = &slot.contract.id;
        let set_here = set.and_then(|(set, resolver)| Some((set.function_set_on(id)?, resolver)));
        // Planned before it is placed: what its wires bind is not known yet.
        // TODO(3D) the dimension its other wires bind, so a `Position` subject of a UiNode placed in
        // 3D by them is not given the 2D function standing in for it.
        if !places_a_function(slot, Dimension::default()) {
            if set_here.is_some() {
                return Err(user_error!(
                    "a default sets a function on '{id}' of '{}', which places none",
                    holder.name
                )
                .fix(format!("set a value on '{id}', or nothing")));
            }
            continue;
        }
        if is_fed(id) {
            continue;
        }
        let (function, resolved) = match (set_here, &slot.default_function) {
            (Some(set), _) => set,
            (None, Some(declared)) => (declared, holder.resolved),
            (None, None) => continue,
        };
        let in_its_default = || format!("placing the default of the input '{id}'");
        let Some(&default) = resolved.get(&function.entry) else {
            continue;
        };
        let scene = scenes.get(default)?;
        if placing.contains(&default) {
            let names: Vec<&str> = (placing.iter())
                .filter_map(|outer| scenes.name(*outer))
                .collect();
            return Err(user_error!(
                "the default function '{}' places itself, through {}",
                scene.name(),
                names.join(", then ")
            )
            .fix(format!(
                "declare another default in '{}', or none",
                scene.name()
            )));
        }
        let its_interface = scene.interface().ready_or_error()?;
        if let Some(unknown) =
            (function.inputs.keys()).find(|input| its_interface.input(input.as_str()).is_none())
        {
            return Err(user_error!(
                "the default function '{}' has no input '{unknown}' to set",
                scene.name()
            )
            .fix("set one of its inputs, or none"))
            .with_context(in_its_default);
        }
        let output = output_feeding(slot, interface, its_interface)
            .with_context(|| format!("'{}'", scene.name()))
            .with_context(in_its_default)?;
        let arguments = arguments_passed_by(slot, scene.name(), its_interface)?;
        let is_fed = |input: &SlotId| {
            arguments.contains(input) || function.values().any(|(set, _)| set == input)
        };
        placing.push(default);
        let nested = defaults_of(
            scenes,
            Holder::of_scene(scene)?,
            Some((function, resolved)),
            &is_fed,
            placing,
        );
        placing.pop();
        let values = (function.values())
            .map(|(input, value)| (input.clone(), value.clone()))
            .collect();
        placed.push(DefaultToPlace {
            input: id.clone(),
            scene: default,
            output,
            values,
            nested: nested.with_context(in_its_default)?,
        });
    }
    Ok(placed)
}

/// The inputs of the scene `name`, of `interface`, that the input `slot` passes as the arguments
/// of the function it reads it as, placed there with nothing else wired into it: Color over Life
/// passes a Color Ramp's `t`. None where `slot` reads its value, or refuses it, for the compile to
/// say why.
fn arguments_passed_by(slot: &InputSlot, name: &str, interface: &Interface) -> Result<Vec<SlotId>> {
    let passable = PassableScene {
        interface,
        label: name.into(),
        user_wires: &UserWires::default(),
    };
    Ok(match passable.read_by(&slot.contract)? {
        Ok(Some(function)) => function.arguments,
        Ok(None) | Err(_) => Vec::new(),
    })
}

/// The output of a function of `candidate` wired into the input `slot` of a scene of `holder`:
/// its first. A user error where it gives none, or, for an input calling it on each row, where it
/// does not fit it.
pub fn output_feeding(
    slot: &InputSlot,
    holder: &Interface,
    candidate: &Interface,
) -> Result<SlotId> {
    if slot.contract.is_called_on_rows() {
        let bound = holder.unbound_binding().bound_types;
        slot.contract.verify_called_on_rows(candidate, &bound)?;
    }
    let output = (candidate.outputs.first()).ok_or_else(|| {
        user_error!("it gives nothing to feed an input with")
            .fix("declare another default function, or none")
    })?;
    Ok(output.contract.id.clone())
}

/// Each placement of `ui_graph` given the placements nested in it, the scene with `implicit` its
/// renderer and each bridged wire its steps ([`plan_placements`]): what the editor's document
/// holds, for a graph built without one. Also the table each Table input of its placements holds
/// as placed, by its placement and its input, for its driver to fill its tables store with. A
/// user error where a default cannot be placed.
pub fn place_planned(
    ui_graph: &mut UiGraph,
    scenes: &Scenes,
    implicit: Option<ImplicitRenderer>,
) -> Result<Vec<(Producer, SlotPath, AuthoredTable)>> {
    let PlacementPlan {
        removed,
        held,
        nested,
        tables,
        errors,
    } = plan_placements(ui_graph, &ui_graph.owned_entry_copies, scenes, implicit)?;
    if let Some((node, error)) = errors.into_iter().next() {
        let label = (ui_graph.nodes.iter())
            .find(|ui_node| Producer::UiNode(ui_node.id()) == node)
            .map_or(Cow::Borrowed("?"), UiNode::label);
        return Err(error.context(format!("the node '{label}'")));
    }
    // Only its UiNodes and what it holds apart are planned: a nested placement goes with its holder.
    let removed_nodes: Vec<NodeId> = (removed.iter().copied())
        .filter_map(Producer::ui_node)
        .collect();
    remove_nodes(ui_graph, &removed_nodes);
    let is_removed = |id: ScenePlacementId| removed.contains(&Producer::Placement(id));
    if (ui_graph.renderer.as_ref()).is_some_and(|renderer| is_removed(renderer.id)) {
        ui_graph.renderer = None;
    }
    for wire in &mut ui_graph.connections {
        wire.bridge.retain(|_, step| !is_removed(step.id));
    }
    for held in held {
        hold(ui_graph, &held)?;
    }
    for (owner, input, nested) in nested {
        nest(ui_graph, owner, input, nested.to_nested())?;
    }
    Ok(tables)
}

/// Holds `held` in what holds it in `ui_graph`: the scene, or the wire it is a step of, at its rank.
pub(super) fn hold(ui_graph: &mut UiGraph, held: &HeldToPlace) -> Result<()> {
    let placement = held.to_placement();
    match &held.held_by {
        HeldBy::Renderer => ui_graph.renderer = Some(placement),
        HeldBy::BridgeStep {
            wire: WireInto { node, input },
            hop,
        } => {
            let to = (ui_graph.nodes.iter()).position(|ui_node| ui_node.id() == *node);
            let wire = (ui_graph.connections.iter_mut()).find(|wire| {
                Some(wire.to.0) == to
                    && wire.to_input.slot == *input
                    && wire.to_input.member.is_root()
            });
            let wire = wire.with_internal_context(|| {
                format!("routing the wire into '{input}' of node {node}, which is gone")
            })?;
            wire.bridge.insert(*hop, placement);
        }
    }
    Ok(())
}

/// Nests `nested` in the input `input` of the placement `owner` of `ui_graph`: a UiNode's, one
/// nested in it or held apart, or an Input UiNode's function standing in for its input.
fn nest(
    ui_graph: &mut UiGraph,
    owner: Producer,
    input: SlotId,
    nested: NestedUiPlacement,
) -> Result<()> {
    let id = match owner {
        Producer::UiNode(owner) => {
            let intrinsic_input = (ui_graph.nodes.iter_mut())
                .find(|node| matches!(node.kind(), UiNodeKind::Input(_)) && node.id() == owner);
            if let Some(node) = intrinsic_input
                && input == default_function_input()
            {
                node.nested_mut().insert(input, nested);
                return Ok(());
            }
            owner.of_its_placement()
        }
        Producer::Placement(id) => id,
        Producer::Layer(layer) => {
            return Err(internal_error!(
                "nesting a placement in the layer {layer}, which no graph holds"
            ));
        }
    };
    let placement =
        (ui_graph.outermost_placements_mut()).find_map(|placement| placement.placement_mut(id));
    if let Some(placement) = placement {
        placement.nested.insert(input, nested);
        return Ok(());
    }
    Err(internal_error!(
        "nesting a placement in {owner}, which is no placement"
    ))
}

impl PlacementsView for UiGraph {
    type Values = CompileTimeValues;

    // Only its UiNodes and what it holds apart: placed whole, a nested placement is never planned
    // again.
    fn holders(&self) -> Vec<ViewedHolder<'_, CompileTimeValues>> {
        let canvas = (self.nodes.iter()).map(|node| ViewedHolder {
            id: Producer::UiNode(node.id()),
            kind: ViewedKind::UiNode(&node.kind),
            at: ViewedAt::Canvas,
            enabled: node.enabled,
        });
        fn apart(placement: &Placement, held_by: HeldBy) -> ViewedHolder<'_, CompileTimeValues> {
            ViewedHolder {
                id: Producer::Placement(placement.id),
                kind: ViewedKind::Placement(placement),
                at: ViewedAt::Held(held_by),
                enabled: true,
            }
        }
        let renderer = (self.renderer.iter()).map(|renderer| apart(renderer, HeldBy::Renderer));
        let steps = (self.connections.iter()).flat_map(|wire| {
            let node = self.nodes.get(wire.to.0).map(UiNode::id);
            (wire.bridge.iter()).filter_map(move |(&hop, step)| {
                let held_by = HeldBy::BridgeStep {
                    wire: WireInto {
                        node: node?,
                        input: wire.to_input.slot.clone(),
                    },
                    hop,
                };
                Some(apart(step, held_by))
            })
        });
        canvas.chain(renderer).chain(steps).collect()
    }

    // A placement nested in an input, never planned again, has nothing wired into it.
    fn wired_into(&self, node: Producer, input: &SlotId) -> Option<Producer> {
        let node = match node {
            Producer::UiNode(node) => node,
            Producer::Placement(id) => {
                let placement =
                    (self.outermost_placements()).find(|outermost| outermost.id == id)?;
                return Some(Producer::Placement(
                    placement.nested.get(input)?.placement.id,
                ));
            }
            Producer::Layer(_) => return None,
        };
        let to = self.nodes.iter().position(|ui_node| ui_node.id() == node)?;
        let wire = (self.connections.iter())
            .find(|wire| wire.to == UiNodeIndex(to) && wire.to_input.slot == *input);
        if let Some(wire) = wire {
            return Some(Producer::UiNode(self.nodes.get(wire.from.0)?.id()));
        }
        let nested = self.nodes.get(to)?.nested().get(input)?;
        Some(Producer::Placement(nested.placement.id))
    }

    fn holds_table(&self, _: Producer, _: &SlotPath) -> bool {
        false
    }

    // Planned once, its nested defaults' arguments left out as they are placed
    // (`arguments_passed_by`); a UiNode wired into an input reading it as a function keeps its
    // defaults, which that input never reads.
    fn is_function_argument(&self, _: Producer, _: &SlotId) -> bool {
        false
    }

    // Built against the scenes it is planned with, which hold each interface it reads.
    fn is_interface_ready(&self, _: Producer) -> bool {
        true
    }

    fn bridged_wires(&self, scenes: &Scenes) -> Vec<BridgedWire> {
        declared_bridged_wires(self, scenes)
    }
}

/// The table the Table input `input` of a UiNode holds as placed: the rows `set` - its holder's
/// default sets them ([`Placement::values_set_by_owner`]) -, else those its input declares, else
/// none (`AuthoredTable::of_declared`). `None` for an input taking no Table.
pub fn placed_table(
    input: &InputSlot,
    set: Option<&serde_json::Value>,
) -> Result<Option<AuthoredTable>> {
    let Some(named) = input.contract.slot_type().named_table() else {
        return Ok(None);
    };
    let rows = match set {
        Some(written) => TableRows::read(&named, written)?,
        None => input.default_rows.clone().unwrap_or_default(),
    };
    let table = AuthoredTable::of_declared(&named, &rows)
        .with_context(|| format!("creating the table of the input '{}'", input.contract.id))?;
    Ok(Some(table))
}

/// `ui_graph` without the UiNodes `removed`, nor the wires into or out of them.
fn remove_nodes(ui_graph: &mut UiGraph, removed: &[NodeId]) {
    if removed.is_empty() {
        return;
    }
    let mut new_index = Vec::with_capacity(ui_graph.nodes.len());
    let mut kept = 0;
    for node in &ui_graph.nodes {
        if removed.contains(&node.id()) {
            new_index.push(None);
        } else {
            new_index.push(Some(UiNodeIndex(kept)));
            kept += 1;
        }
    }
    ui_graph.nodes.retain(|node| !removed.contains(&node.id()));
    ui_graph.connections = std::mem::take(&mut ui_graph.connections)
        .into_iter()
        .filter_map(|wire| {
            Some(UiConnection {
                from: (*new_index.get(wire.from.0)?)?,
                to: (*new_index.get(wire.to.0)?)?,
                ..wire
            })
        })
        .collect();
}
