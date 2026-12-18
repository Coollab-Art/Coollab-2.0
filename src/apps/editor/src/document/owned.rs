//! What a graph or a Switcher places itself, which the canvas hides, none of it a UiNode: the
//! functions placed into inputs nothing else is wired into - their defaults, a layer's transition
//! and blend among them, or the scenes the user picks -, each a placement nested in the one whose
//! input it feeds (`scene_format::ScenePlacement::nested`), and what a graph holds off its canvas
//! ([`HeldBy`]): the renderer of a particle scene placing none, and the steps of a wire's bridge.
//! The document converges to holding them, and the tables of its placements' inputs, after each
//! command, and after what changes it off the history
//! ([`Document::converge_placements_and_tables`]).

use super::Derived;
use super::scene::{GraphSource, NestedAt};
use super::{
    Document, Edit, HolderId, NestedPlacement, NodeId, ProjectedValues, StoredKind, SwitcherSource,
    input_id, output_id, wire_pin,
};
use coollab_formats::places_a_function;
use coollab_formats::ui_graph::{
    BridgedWire, HeldBy, ImplicitRenderer, NestedToPlace, PlacementPlan, PlacementsView, Producer,
    ViewedAt, ViewedHolder, ViewedKind, WireInto, owned_id, places_a_renderer, plan_placements,
};
use coollab_formats::{FedInput, default_particle_renderer, output_feeding};
use coollab_scenes::SceneLibrary;
use egui_noodle::{InPin, OutPin, OutputId, Wire};
use scene_format::{SceneId, Scenes};
use slots::{BoundTypes, Dimension, InputSlot, Interface, OutputContent, SlotId, SlotPath};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, internal_error};

/// An input of a UiNode taking a function ([`Document::function_inputs`]): what a scene picked
/// for it, or wired into it, must fit.
pub struct FunctionInput<'a> {
    pub node: NodeId,
    pub slot: &'a InputSlot,
    pub takes: TakesAFunction<'a>,
}

/// How an input takes a function, which says what fits it.
pub enum TakesAFunction<'a> {
    /// Calls a scene on each row of a Table, at the types its UiNode is bound to
    /// (`slots::InputSlotContract::verify_called_on_rows`).
    CalledOnEachRow { bound: &'a BoundTypes },
    /// Places a scene in place of its default, as an input of `holder`, its UiNode's entry, placed
    /// in `dimension`.
    InPlaceOfDefault {
        holder: &'a Interface,
        dimension: Dimension,
    },
}

impl FunctionInput<'_> {
    pub fn id(&self) -> &SlotId {
        &self.slot.contract.id
    }
}

impl Document {
    /// The placement nested in the input `input` of `owner`.
    pub fn owned_at(&self, owner: impl Into<HolderId>, input: &SlotId) -> Option<NodeId> {
        let nested = self.nested_in_inputs_of(owner)?.get(input)?;
        Some(NodeId::placing(nested.placement.id))
    }

    /// The output of the placement `node`, nested in an input, feeding that input
    /// ([`coollab_formats::output_feeding`]): what a wire from it into the input, on the canvas,
    /// comes from. An error where it is nested in no input, while the pins of it or of its
    /// holder are not known, and where its scene does not say which output.
    pub fn nested_output(&self, node: NodeId) -> Result<OutputId> {
        let at = (self.nested_at(node))
            .with_internal_context(|| format!("node {node} is nested in no input"))?;
        let nested = (self.nested_in_inputs_of(at.holder))
            .and_then(|nested| nested.get(&at.input))
            .with_internal_context(|| format!("node {node} is nested in a holder gone"))?;
        let into = match at.holder {
            HolderId::Layer(_) => FedInput::of_layer(&at.input)
                .with_internal_context(|| format!("a layer has no input '{}'", at.input))?,
            HolderId::Node(holder) => {
                let interface = (self.derived(holder).and_then(Derived::interface))
                    .with_context(|| format!("node {holder} is still being read"))?;
                let slot = (interface.input(at.input.as_str()))
                    .with_context(|| format!("node {holder} no longer has '{}'", at.input))?;
                FedInput::Slot {
                    slot,
                    holder: interface,
                }
            }
        };
        feeding_output(into, nested)
    }

    /// The steps of the bridge the wire into `to` goes through, in order
    /// ([`HeldBy::BridgeStep`]).
    pub fn bridge_steps(&self, to: InPin<NodeId>) -> Vec<NodeId> {
        let Some(source) = self.graph_source_of(to.node) else {
            return Vec::new();
        };
        source.bridge_steps(to).map(|(_, step, _)| step).collect()
    }

    /// The steps of the bridges of the wires into `node` ([`HeldBy::BridgeStep`]), each with the
    /// input of its wire.
    pub fn bridge_steps_into(&self, node: NodeId) -> Vec<(InPin<NodeId>, NodeId)> {
        let Some(source) = self.graph_source_of(node) else {
            return Vec::new();
        };
        source.bridge_steps_into(node).collect()
    }

    /// The interface of the entry `node` places, as a scene ([`coollab_formats::UiNodeKind::placed_entry`]):
    /// what says which of its inputs place a function. A rule's own pins, reflected for its
    /// kernels, keep none of its Brick's carriers. `None` for an intrinsic UiNode, or one not
    /// ready.
    pub fn entry_interface(&self, node: NodeId) -> Option<&Arc<Interface>> {
        let entry = self.placement(node)?.placed_entry()?;
        self.compilable_scenes().interface(entry)
    }

    /// The inputs of the UiNode or the placement `node` taking a function, which a scene is
    /// picked for or wired into: those calling it on each row, then those of the entry it places
    /// placing a function while nothing is wired into them (`coollab_formats::places_a_function`),
    /// in place of their default - none of these while it is not ready.
    pub fn function_inputs(&self, node: NodeId) -> Vec<FunctionInput<'_>> {
        let Some(derived) = self.derived(node) else {
            return Vec::new();
        };
        let mut inputs: Vec<FunctionInput> = (derived.inputs_called_on_rows())
            .map(|slot| FunctionInput {
                node,
                slot,
                takes: TakesAFunction::CalledOnEachRow {
                    bound: derived.bound_types(),
                },
            })
            .collect();
        if let Some(holder) = self.entry_interface(node) {
            let dimension = derived.bound_types().dimension();
            let placing: Vec<FunctionInput> = (holder.positional_inputs())
                .filter(|slot| places_a_function(slot, dimension))
                .filter(|slot| !inputs.iter().any(|it| it.id() == &slot.contract.id))
                .map(|slot| FunctionInput {
                    node,
                    slot,
                    takes: TakesAFunction::InPlaceOfDefault { holder, dimension },
                })
                .collect();
            inputs.extend(placing);
        }
        inputs
    }

    /// The input `slot` of `node` taking a function ([`Self::function_inputs`]).
    pub fn function_input(&self, node: NodeId, slot: &SlotId) -> Option<FunctionInput<'_>> {
        (self.function_inputs(node).into_iter()).find(|input| input.id() == slot)
    }

    /// `holder`, and the placements nested in it at any depth, as the functions of their inputs:
    /// what removing it removes with it.
    pub fn nested_in(&self, holder: impl Into<HolderId>) -> BTreeSet<HolderId> {
        let holder = holder.into();
        let index = (self.scene_of(holder).and_then(|scene| self.scene(scene))).and_then(|scene| {
            match (scene.graph_source(), scene.switcher_source()) {
                (Some(graph), _) => Some(&graph.nested),
                (None, Some(switcher)) => Some(&switcher.nested),
                (None, None) => None,
            }
        });
        let nested = (index.into_iter()).flat_map(|index| nested_under(index, holder));
        std::iter::once(holder)
            .chain(nested.map(HolderId::Node))
            .collect()
    }

    /// What shows `node`: for a placement nested in an input, what holds it off any other - the
    /// canvas UiNode, the Switcher's clip or layer, or a placement its graph holds off its canvas;
    /// for a step of a wire's bridge, the UiNode the wire goes into; else `node` itself, a scene's
    /// renderer among them, which no UiNode shows.
    pub fn outermost_holder(&self, node: NodeId) -> HolderId {
        let root = (self.nested_at(node)).map_or(HolderId::Node(node), |at| at.path.root);
        let held =
            (root.node()).and_then(|root| Some(self.graph_source_of(root)?.held(root)?.held_by));
        match held {
            Some(HeldBy::BridgeStep { wire, .. }) => HolderId::Node(wire.node),
            Some(HeldBy::Renderer) | None => root,
        }
    }

    /// The UiNode of a canvas showing `node` ([`Self::outermost_holder`]): `None` for what no
    /// canvas shows - what a Switcher's clip or layer holds, a particle scene's renderer.
    pub fn shown_as(&self, node: NodeId) -> Option<NodeId> {
        (self.outermost_holder(node).node()).filter(|node| self.node(*node).is_some())
    }

    /// Why each UiNode's or layer's defaults cannot be placed, as the convergence found since the
    /// last call: each shown as a status on it. `None` when none ran since.
    pub fn take_default_failures(&mut self) -> Option<BTreeMap<HolderId, Error>> {
        self.default_failures.take()
    }

    /// Makes the document hold what each graph and each Switcher places itself, and nothing else,
    /// and the table of each Table input of its placements, through `apply`: each held or nested
    /// placement whose holder is gone or no longer reads it, or whose scene is gone, removed with
    /// what it holds - its holder then places its default, or says nothing is picked -, then the
    /// defaults of each input nothing feeds, a layer's transition and blend among them, a
    /// particle scene's renderer while it places none, and the steps of each wire's bridge
    /// (`ui_graph::plan_placements`). With `library`, a project lacking the renderer's copy gets
    /// it first, and an authored scene the copies its defaults resolve to
    /// (`Self::owned_entry_copy_edits`). Run after every command, in its undo entry, and after
    /// what changes the document off the history, the library landing among it. A UiNode whose
    /// interface is not ready yet gets them once it is. An internal error where a second plan
    /// would still change something.
    pub(crate) fn converge_placements_and_tables(
        &mut self,
        library: Option<&SceneLibrary>,
        apply: &mut dyn FnMut(&mut Document, Edit) -> Result<()>,
    ) -> Result<()> {
        if let Some(library) = library {
            for edit in self.implicit_renderer_copy_edits(library)? {
                apply(self, edit)?;
            }
            for edit in self.owned_entry_copy_edits(library)? {
                apply(self, edit)?;
            }
        }
        for edit in self.wires_moved_onto_renamed_outputs() {
            apply(self, edit)?;
        }
        let (edits, failures) = self.edits_converging_placements()?;
        for edit in edits {
            apply(self, edit)?;
        }
        self.default_failures = Some(failures);
        let (edits, _) = self.edits_converging_placements()?;
        if !edits.is_empty() {
            return Err(internal_error!(
                "the nodes placed for the inputs of others do not settle: {} edits left",
                edits.len()
            ));
        }
        Ok(())
    }

    /// The edits moving each wire out of an output a copy's new version no longer has (a library
    /// update renaming it) onto the one a placement nested in the wire's input would be fed from
    /// ([`output_feeding`]). Left hidden, as the canvas hides a wire out of a pin its UiNode no
    /// longer draws: a wire out of a scene of the project's own, whose user removed the output; a
    /// wire whose source has an output holding members, which the wire may name, split or not; and
    /// one whose output its scene cannot tell, or whose UiNodes are still being read.
    fn wires_moved_onto_renamed_outputs(&self) -> Vec<Edit> {
        let mut edits = Vec::new();
        for (_, _, source) in self.authored_scenes() {
            for wire in source.held_wires() {
                if let Some(moved) = self.moved_onto_renamed_output(source, wire) {
                    edits.push(Edit::Rewire(moved));
                }
            }
        }
        edits
    }

    /// `wire`, of the graph `source`, moved as [`Self::wires_moved_onto_renamed_outputs`] says;
    /// `None` where it stays.
    fn moved_onto_renamed_output(
        &self,
        source: &GraphSource,
        wire: Wire<NodeId>,
    ) -> Option<Wire<NodeId>> {
        let from = source.node(wire.from.node)?.payload.derived();
        let to = source.node(wire.to.node)?.payload.derived();
        let (Some(from_interface), Some(to_interface)) = (from.interface(), to.interface()) else {
            return None;
        };
        if from.output_pin(wire.from.output).is_some() || to.input_pin(wire.to.input).is_none() {
            return None;
        }
        let is_a_copy = (self.placement(wire.from.node)?.placed_entry())
            .and_then(|entry| self.scene(entry))
            .is_some_and(|scene| scene.authored_spec().is_none());
        let holds_members = (from_interface.outputs.iter())
            .any(|output| !matches!(output.contract.content, OutputContent::Leaf(_)));
        if !is_a_copy || holds_members {
            return None;
        }
        let into = FedInput::Slot {
            slot: to.scene_input(wire.to.input)?,
            holder: to_interface,
        };
        let name = self.name_of(wire.from.node)?;
        let output = output_feeding(into, &name, from_interface, None).ok()?;
        Some(Wire {
            from: OutPin {
                node: wire.from.node,
                output: output_id(output.contract.id.as_str()),
            },
            ..wire
        })
    }

    /// The edits copying the renderer a particle scene draws with while it places none
    /// ([`default_particle_renderer`]) from `library`, where the project holds a particle scene
    /// placing no renderer of its own and no copy of it.
    fn implicit_renderer_copy_edits(&self, library: &SceneLibrary) -> Result<Vec<Edit>> {
        let draws_implicitly = (self.authored_scenes()).any(|(_, in_project, source)| {
            in_project.particle_settings().is_some()
                && !places_a_renderer(&PlanView::of(source), self.compilable_scenes())
        });
        if !draws_implicitly || self.implicit_renderer_copy().is_some() {
            return Ok(Vec::new());
        }
        let renderer = default_particle_renderer().entry_id()?;
        let entry = (library.find(&renderer))
            .with_internal_context(|| format!("copying {renderer}, which the library lacks"))?;
        let version = super::NewVersion::of_entry(entry);
        let (_, edits) = self.copy_edits(entry.display_name(), version, library)?;
        Ok(edits)
    }

    /// The edits [`Self::converge_placements_and_tables`] applies, of every graph and every
    /// Switcher, and why the defaults of each UiNode or layer it names cannot be placed.
    fn edits_converging_placements(&self) -> Result<(Vec<Edit>, BTreeMap<HolderId, Error>)> {
        let mut edits = Vec::new();
        let mut failures = BTreeMap::new();
        let renderer = self.implicit_renderer_copy();
        for (scene, in_project, source) in self.authored_scenes() {
            let implicit =
                (in_project.particle_settings().and(renderer)).map(|renderer| ImplicitRenderer {
                    particle_scene: scene,
                    renderer,
                });
            let own_defaults = &in_project.dependencies().owned_entry_copies;
            let view = PlanView::of(source);
            let plan = plan_placements(&view, own_defaults, self.compilable_scenes(), implicit)?;
            failures.extend(
                (plan.errors.iter()).map(|(node, error)| (holder_of(*node), error.clone())),
            );
            edits.extend(plan_edits(&|node| source.nested_at(node), scene, plan)?);
        }
        for (scene, in_project, source) in self.switchers() {
            let own_defaults = &in_project.dependencies().owned_entry_copies;
            let view = SwitcherPlanView { source };
            let plan = plan_placements(&view, own_defaults, self.compilable_scenes(), None)?;
            failures.extend(
                (plan.errors.iter()).map(|(node, error)| (holder_of(*node), error.clone())),
            );
            edits.extend(plan_edits(&|node| source.nested_at(node), scene, plan)?);
        }
        Ok((edits, failures))
    }
}

/// The output of `nested` feeding `into`, by the id of its pin ([`output_feeding`]): an error
/// while its pins are not known, and where its scene does not say which output.
pub(super) fn feeding_output(into: FedInput, nested: &NestedPlacement) -> Result<OutputId> {
    let placement = &nested.placement;
    let interface = (placement.values.derived.interface())
        .with_context(|| format!("'{}' is still being read", placement.label))?;
    let chosen = nested.chosen_output.as_ref();
    let output = output_feeding(into, &placement.label, interface, chosen)?;
    Ok(output_id(output.contract.id.as_str()))
}

/// What nests `nested` in the input `input` of `owner` - a UiNode, a Switcher's clip or layer, or
/// a placement nested in turn: a scene the user picks there, or a default, feeding it from the
/// output its scene says ([`output_feeding`]).
pub fn nesting_edit(owner: HolderId, input: SlotId, nested: NestedToPlace) -> Edit {
    Edit::AddOwned {
        id: NodeId::placing(nested.id),
        owner,
        input,
        chosen_output: None,
        kind: StoredKind::placing_scene(nested.scene),
        values_set_by_owner: nested.values_set_by_owner,
    }
}

/// What applies `plan`, of the graph or the Switcher of the scene `scene` whose placements nested
/// in an input `nested_at` says where they are: each function of an input nested in its holder,
/// each placement a graph holds off its canvas held where it goes.
fn plan_edits<'a>(
    nested_at: &dyn Fn(NodeId) -> Option<&'a NestedAt>,
    scene: SceneId,
    plan: PlacementPlan,
) -> Result<Vec<Edit>> {
    // Only a placement is ever removed. One nested in another removed goes with it.
    let removed: BTreeSet<NodeId> = (plan.removed.iter().copied())
        .filter_map(|removed| holder_of(removed).node())
        .collect();
    let nested_in_removed = |node: NodeId| {
        let mut holder = nested_at(node).and_then(|at| at.holder.node());
        while let Some(held_by) = holder {
            if removed.contains(&held_by) {
                return true;
            }
            holder = nested_at(held_by).and_then(|at| at.holder.node());
        }
        false
    };
    let mut edits: Vec<Edit> = (removed.iter().copied())
        .filter(|node| !nested_in_removed(*node))
        .map(Edit::RemoveNode)
        .collect();
    for held in plan.held {
        edits.push(Edit::AddHeld {
            id: NodeId::placing(held.id),
            scene,
            held_by: held.held_by.map_wire(|wire| wire_pin(&wire)),
            kind: StoredKind::placing_scene(held.scene),
        });
    }
    for (owner, input, nested) in plan.nested {
        edits.push(nesting_edit(holder_of(owner), input, nested));
    }
    for (node, slot, table) in plan.tables {
        let node = (holder_of(node).node())
            .with_internal_context(|| format!("adding a table to {node}, which is no placement"))?;
        edits.push(Edit::AddNodeTable { node, slot, table });
    }
    Ok(edits)
}

/// The id the document knows `producer` by: a placement nested in an input is addressed by an id
/// of the same value as its placement's, as a canvas UiNode placing a scene is.
fn holder_of(producer: Producer) -> HolderId {
    match producer {
        Producer::UiNode(id) => HolderId::Node(id),
        Producer::Placement(id) => HolderId::Node(NodeId::placing(id)),
        Producer::Layer(id) => HolderId::Layer(id),
    }
}

/// The producer the planner reads `holder` of a Switcher as.
fn switcher_producer(holder: HolderId) -> Producer {
    match holder {
        HolderId::Node(node) => Producer::Placement(node.of_its_placement()),
        HolderId::Layer(layer) => Producer::Layer(layer),
    }
}

/// The id of the placement of `scene` nested in the input `input` of the UiNode or the placement
/// `owner`, as [`owned_id`] derives it.
pub fn owned_node_id(owner: NodeId, input: &SlotId, scene: SceneId) -> NodeId {
    // Derived from the value of the owner's id, which an owner of either kind shares.
    NodeId::placing(owned_id(Producer::UiNode(owner), input, scene))
}

impl GraphSource {
    /// What the planner reads `id` as: a placement nested in an input or held off the canvas,
    /// else a UiNode.
    fn producer_of(&self, id: NodeId) -> Producer {
        match self.node(id) {
            Some(_) => Producer::UiNode(id),
            None => Producer::Placement(id.of_its_placement()),
        }
    }

    /// What is held off its canvas as the placement `id`, or nested in an input as it.
    pub(super) fn placement_off_canvas(&self, id: NodeId) -> Option<&super::Placement> {
        match self.held(id) {
            Some(held) => Some(&held.placement),
            None => self.nested_placement_of(id),
        }
    }
}

/// The placements of `index` nested, at any depth, in `holder`.
pub(super) fn nested_under(
    index: &BTreeMap<NodeId, NestedAt>,
    holder: HolderId,
) -> impl Iterator<Item = NodeId> + '_ {
    (index.keys().copied()).filter(move |nested| {
        let mut held_by = index.get(nested).map(|at| at.holder);
        while let Some(holding) = held_by {
            if holding == holder {
                return true;
            }
            held_by = (holding.node()).and_then(|holding| Some(index.get(&holding)?.holder));
        }
        false
    })
}

/// What [`plan_placements`] reads of a graph: its canvas UiNodes, what it holds off its canvas,
/// and the placements nested in them.
struct PlanView<'a> {
    source: &'a GraphSource,
}

impl<'a> PlanView<'a> {
    fn of(source: &'a GraphSource) -> Self {
        Self { source }
    }
}

impl PlacementsView for PlanView<'_> {
    type Values = ProjectedValues;

    fn holders(&self) -> Vec<ViewedHolder<'_, ProjectedValues>> {
        let source = self.source;
        let canvas = (source.nodes()).map(|(id, node)| ViewedHolder {
            id: Producer::UiNode(id),
            kind: ViewedKind::UiNode(node.payload.node.kind()),
            at: ViewedAt::Canvas,
            enabled: node.payload.node.enabled(),
        });
        // A step of a wire not plugged yet - its UiNode's pins not derived, or its input gone - is
        // left out, as `bridged_wires` leaves out its wire: the planner neither keeps nor replaces
        // it, nor nests a default in the input its wire is routed into. It stays as the document
        // holds it until its wire plugs again.
        let held = (source.held.iter()).filter_map(|(id, held)| {
            Some(ViewedHolder {
                id: Producer::Placement(id.of_its_placement()),
                kind: ViewedKind::Placement(&held.placement),
                at: ViewedAt::Held(source.held_by_slot(held.held_by)?),
                enabled: true,
            })
        });
        let nested = (source.nested.iter()).filter_map(|(id, at)| {
            Some(ViewedHolder {
                id: Producer::Placement(id.of_its_placement()),
                kind: ViewedKind::Placement(source.nested_placement(&at.path)?),
                at: ViewedAt::Nested {
                    holder: source.producer_of(at.holder.node()?),
                    input: &at.input,
                },
                enabled: true,
            })
        });
        canvas.chain(held).chain(nested).collect()
    }

    fn wired_into(&self, node: Producer, input: &SlotId) -> Option<Producer> {
        let source = self.source;
        let node = holder_of(node).node()?;
        let to = InPin {
            node,
            input: input_id(input.as_str()),
        };
        if let Some(from) = source.wired_into.get(&to) {
            return Some(Producer::UiNode(*from));
        }
        let nested = source.nested_in_inputs_of(node)?.get(input)?;
        Some(Producer::Placement(nested.placement.id))
    }

    fn holds_table(&self, node: Producer, slot: &SlotPath) -> bool {
        let source = self.source;
        let Some(id) = holder_of(node).node() else {
            return false;
        };
        match source.node(id) {
            Some(node) => node.payload.node.tables().contains_key(slot),
            None => (source.placement_off_canvas(id))
                .is_some_and(|placement| placement.values.values.tables.contains_key(slot)),
        }
    }

    fn is_function_argument(&self, node: Producer, input: &SlotId) -> bool {
        (self.derived_of(node)).is_some_and(|derived| derived.is_function_argument(input))
    }

    fn is_interface_ready(&self, node: Producer) -> bool {
        (self.derived_of(node)).is_some_and(|derived| derived.interface().is_some())
    }

    fn bridged_wires(&self, _: &Scenes) -> Vec<BridgedWire> {
        self.source.bridged_wires()
    }
}

impl PlanView<'_> {
    /// What the projection derived of the UiNode or the placement `node`.
    fn derived_of(&self, node: Producer) -> Option<&Derived> {
        let id = holder_of(node).node()?;
        match self.source.node(id) {
            Some(node) => Some(node.payload.derived()),
            None => {
                (self.source.placement_off_canvas(id)).map(|placement| &placement.values.derived)
            }
        }
    }
}

/// What [`plan_placements`] reads of a Switcher: its layers, its clips, and the placements nested
/// in them. It has no wire.
struct SwitcherPlanView<'a> {
    source: &'a SwitcherSource,
}

impl PlacementsView for SwitcherPlanView<'_> {
    type Values = ProjectedValues;

    fn holders(&self) -> Vec<ViewedHolder<'_, ProjectedValues>> {
        let source = self.source;
        let layers = (source.layers.keys()).map(|layer| ViewedHolder {
            id: Producer::Layer(*layer),
            kind: ViewedKind::Layer,
            at: ViewedAt::Grid,
            enabled: true,
        });
        let clips = (source.clips.values()).map(|clip| ViewedHolder {
            id: Producer::Placement(clip.placement.id),
            kind: ViewedKind::Placement(&clip.placement),
            at: ViewedAt::Grid,
            enabled: true,
        });
        let nested = (source.nested.iter()).filter_map(|(id, at)| {
            Some(ViewedHolder {
                id: Producer::Placement(id.of_its_placement()),
                kind: ViewedKind::Placement(source.nested_placement(&at.path)?),
                at: ViewedAt::Nested {
                    holder: switcher_producer(at.holder),
                    input: &at.input,
                },
                enabled: true,
            })
        });
        layers.chain(clips).chain(nested).collect()
    }

    fn wired_into(&self, node: Producer, input: &SlotId) -> Option<Producer> {
        let nested = self
            .source
            .nested_in_inputs_of(holder_of(node))?
            .get(input)?;
        Some(Producer::Placement(nested.placement.id))
    }

    fn holds_table(&self, node: Producer, slot: &SlotPath) -> bool {
        (self.placement_of(node))
            .is_some_and(|placement| placement.values.values.tables.contains_key(slot))
    }

    fn is_function_argument(&self, node: Producer, input: &SlotId) -> bool {
        (self.placement_of(node))
            .is_some_and(|placement| placement.values.derived.is_function_argument(input))
    }

    // A layer's inputs are its own.
    fn is_interface_ready(&self, node: Producer) -> bool {
        match node {
            Producer::Layer(_) => true,
            Producer::UiNode(_) | Producer::Placement(_) => (self.placement_of(node))
                .is_some_and(|placement| placement.values.derived.interface().is_some()),
        }
    }

    fn bridged_wires(&self, _: &Scenes) -> Vec<BridgedWire> {
        Vec::new()
    }
}

impl SwitcherPlanView<'_> {
    /// The clip, or the placement nested in a clip or a layer, `node` is; `None` for a layer.
    fn placement_of(&self, node: Producer) -> Option<&super::Placement> {
        self.source.placement_of(holder_of(node).node()?)
    }
}

impl GraphSource {
    /// Its wires plugging through a bridge, as the projection plugs them, at their UiNodes'
    /// placements.
    pub(super) fn bridged_wires(&self) -> Vec<BridgedWire> {
        (self.plugs.iter())
            .filter_map(|(to, projected)| {
                let bridge = projected.plug.bridge()?;
                let WireInto { node, input } = self.wire_into(*to)?;
                Some(BridgedWire {
                    node,
                    input,
                    bridge,
                })
            })
            .collect()
    }
}

impl Document {
    /// [`Self::converge_placements_and_tables`] off the undo history: after what changes an
    /// interface outside of a command - a rule reflected, another session's edits merged, a
    /// project opened, an undo or a redo.
    pub(crate) fn converge_placements_and_tables_unrecorded(
        &mut self,
        library: Option<&SceneLibrary>,
    ) -> Result<()> {
        self.converge_placements_and_tables(library, &mut |document, edit| {
            document.apply_unrecorded(vec![edit])
        })
    }
}
