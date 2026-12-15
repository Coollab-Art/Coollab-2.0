//! What a graph places itself, which the canvas hides: the functions placed into inputs nothing
//! else is wired into - their defaults, or the scenes the user picks -, each a placement nested in
//! the one whose input it feeds (`scene_format::ScenePlacement::nested`), and the UiNodes the graph
//! owns ([`ui_graph::Owner`]), the renderer of a particle scene placing none and the steps of a
//! bridge. The document converges to holding them, and the tables of its placements' inputs, after
//! each command, and after what changes it off the history
//! ([`Document::converge_owned_nodes_and_tables`]).

use super::scene::GraphSource;
use super::{Document, Edit, NodeId, StoredKind, input_id, output_id};
use coollab_formats::UiNodeKind;
use coollab_formats::default_particle_renderer;
use coollab_formats::places_a_function;
use coollab_formats::ui_graph::{
    self, BridgedWire, ImplicitRenderer, NestedToPlace, OwnedNodesView, OwnedPlan, Producer,
    UiNodeView, owned_id, places_a_renderer, plan_owned_nodes,
};
use coollab_scenes::SceneLibrary;
use egui::Pos2;
use egui_noodle::InPin;
use scene_format::{SceneId, Scenes};
use slots::{BoundTypes, Dimension, InputSlot, Interface, SlotId, SlotPath};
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
    /// The placement nested in the input `input` of the UiNode or the placement `owner`.
    pub fn owned_at(&self, owner: NodeId, input: &SlotId) -> Option<NodeId> {
        let nested = self.nested_in_inputs_of(owner)?.get(input)?;
        Some(NodeId::placing(nested.placement.id))
    }

    /// The UiNodes the wire into `to` goes through, owned by it, in order
    /// (`ui_graph::Owner::Wire`).
    pub fn bridge_nodes(&self, to: InPin<NodeId>) -> Vec<NodeId> {
        let Some(source) = self.graph_source_of(to.node) else {
            return Vec::new();
        };
        let Some(slot) = (source.node(to.node))
            .and_then(|node| node.payload.derived().input_pin(to.input))
            .map(|pin| pin.path.slot.clone())
        else {
            return Vec::new();
        };
        let mut steps: Vec<(u8, NodeId)> = (source.owned_by.get(&to.node).into_iter().flatten())
            .filter_map(|owned| match source.node(*owned)?.payload.node.owner()? {
                ui_graph::Owner::Wire { input, hop, .. } if *input == slot => Some((*hop, *owned)),
                ui_graph::Owner::Wire { .. } | ui_graph::Owner::Scene => None,
            })
            .collect();
        steps.sort();
        steps.into_iter().map(|(_, step)| step).collect()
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

    /// The UiNodes `owner` owns, and those they own in turn, outermost first. A cycle of owners
    /// is refused where an owner is set (`Edit::SetOwner`), so the walk ends.
    pub fn owned_descendants(&self, owner: NodeId) -> Vec<NodeId> {
        let Some(source) = self.graph_source_of(owner) else {
            return Vec::new();
        };
        let mut descendants = Vec::new();
        let mut owners = vec![owner];
        while let Some(owner) = owners.pop() {
            for owned in source.owned_by.get(&owner).into_iter().flatten() {
                descendants.push(*owned);
                owners.push(*owned);
            }
        }
        descendants
    }

    /// The UiNode or the placement `node`, and the placements nested in it at any depth, as the
    /// functions of their inputs: what removing it removes with it.
    pub fn nested_in(&self, node: NodeId) -> BTreeSet<NodeId> {
        let mut nested = BTreeSet::from([node]);
        if let Some(source) = self.graph_source_of(node) {
            nested.extend(source.nested_under(node));
        }
        if let Some(source) = self.switcher_source_of(node) {
            nested.extend(source.nested_under(node));
        }
        nested
    }

    /// The canvas UiNode the canvas shows `node` inside: the one holding it for a placement
    /// nested in an input, then the owner of its owner, up to one no UiNode owns; `node` itself
    /// when none owns it, or its scene does (a renderer it places).
    pub fn outermost_owner(&self, node: NodeId) -> NodeId {
        let mut outermost = (self.graph_source_of(node))
            .and_then(|source| source.nested_at(node))
            .map_or(node, |at| at.path.node);
        while let Some(owner) = (self.node(outermost))
            .and_then(|it| it.payload.node.owner())
            .and_then(ui_graph::Owner::node)
        {
            outermost = owner;
        }
        outermost
    }

    /// Whether setting `owner` as the UiNode owning `owned` would make a cycle of owners.
    pub(super) fn makes_a_cycle_of_owners(&self, owned: NodeId, owner: NodeId) -> bool {
        owner == owned || self.owned_descendants(owned).contains(&owner)
    }

    /// Why each UiNode's defaults cannot be placed, as the convergence found since the last
    /// call: each shown as a status on it. `None` when none ran since.
    pub fn take_default_failures(&mut self) -> Option<BTreeMap<NodeId, Error>> {
        self.default_failures.take()
    }

    /// Makes the document hold what each graph places itself, and nothing else, and the table of
    /// each Table input of its placements, through `apply`: each owned UiNode or nested placement
    /// whose owner is gone or no longer reads it, or whose scene is gone, removed with what it
    /// holds - its owner then places its default, or says nothing is picked -, then the defaults
    /// of each input nothing feeds, and a particle scene's renderer while it places none
    /// (`ui_graph::plan_owned_nodes`). With `library`, a project lacking the renderer's copy gets
    /// it first, and an authored scene the copies its image Inputs' default functions resolve to
    /// (`Self::owned_entry_copy_edits`). Run after every command, in its undo entry, and after
    /// what changes the document off the history. A UiNode whose interface is not ready yet gets
    /// them once it is. An internal error where a second plan would still change something.
    pub(crate) fn converge_owned_nodes_and_tables(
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
        let (edits, failures) = self.edits_converging_owned_nodes()?;
        for edit in edits {
            apply(self, edit)?;
        }
        self.default_failures = Some(failures);
        let (edits, _) = self.edits_converging_owned_nodes()?;
        if !edits.is_empty() {
            return Err(internal_error!(
                "the nodes placed for the inputs of others do not settle: {} edits left",
                edits.len()
            ));
        }
        Ok(())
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

    /// The edits [`Self::converge_owned_nodes_and_tables`] applies, of every graph, and why the
    /// defaults of each UiNode it names cannot be placed.
    fn edits_converging_owned_nodes(&self) -> Result<(Vec<Edit>, BTreeMap<NodeId, Error>)> {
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
            let plan = plan_owned_nodes(&view, own_defaults, self.compilable_scenes(), implicit)?;
            failures
                .extend((plan.errors.iter()).map(|(node, error)| (node_of(*node), error.clone())));
            edits.extend(plan_edits(source, scene, plan)?);
        }
        Ok((edits, failures))
    }
}

impl Document {
    /// What nests `nested` in the input `input` of `owner`, a UiNode or a placement nested in
    /// turn: a scene the user picks there.
    pub(crate) fn edits_nesting(
        &self,
        owner: NodeId,
        input: SlotId,
        nested: NestedToPlace,
    ) -> Result<Vec<Edit>> {
        let source = (self.graph_source_of(owner))
            .with_internal_context(|| format!("placing a node for node {owner}, gone"))?;
        let scene = (self.scene_of(owner))
            .with_internal_context(|| format!("node {owner} is in no scene"))?;
        let plan = OwnedPlan {
            nested: vec![(source.producer_of(owner), input, nested)],
            ..OwnedPlan::default()
        };
        plan_edits(source, scene, plan)
    }
}

/// What applies `plan`, of the graph `source` of the scene `scene`: each function of an input
/// nested in its owner, each owned UiNode placed at its owner.
fn plan_edits(source: &GraphSource, scene: SceneId, plan: OwnedPlan) -> Result<Vec<Edit>> {
    // One nested in another removed goes with it.
    let removed: BTreeSet<NodeId> = plan.removed.iter().copied().map(node_of).collect();
    let nested_in_removed = |node: NodeId| {
        let mut holder = source.nested_at(node).map(|at| at.holder);
        while let Some(held_by) = holder {
            if removed.contains(&held_by) {
                return true;
            }
            holder = source.nested_at(held_by).map(|at| at.holder);
        }
        false
    };
    let mut edits: Vec<Edit> = (removed.iter().copied())
        .filter(|node| !nested_in_removed(*node))
        .map(Edit::RemoveNode)
        .collect();
    let mut positions = BTreeMap::new();
    for owned in plan.placed {
        let kind = StoredKind::placing_scene(owned.scene);
        let pos = match owned.owner.node() {
            Some(owner) => (positions.get(&owner).copied())
                .or_else(|| Some(source.node(owner)?.pos))
                .with_internal_context(|| format!("placing a node for node {owner}, gone"))?,
            None => Pos2::ZERO,
        };
        positions.insert(owned.id, pos);
        edits.push(Edit::AddNode {
            id: owned.id,
            scene,
            kind,
            pos,
        });
        edits.push(Edit::SetOwner {
            id: owned.id,
            owner: Some(owned.owner.into()),
            values_set_by_owner: BTreeMap::new(),
        });
    }
    for (owner, input, nested) in plan.nested {
        edits.push(Edit::AddOwned {
            id: NodeId::placing(nested.id),
            owner: node_of(owner),
            input,
            output: output_id(nested.output.as_str()),
            kind: StoredKind::placing_scene(nested.scene),
            values_set_by_owner: nested.values_set_by_owner,
        });
    }
    for (node, slot, table) in plan.tables {
        let node = node_of(node);
        edits.push(Edit::AddNodeTable { node, slot, table });
    }
    Ok(edits)
}

/// The id the document knows `producer` by: a placement nested in an input is addressed by an id
/// of the same value as its placement's, as a canvas UiNode placing a scene is.
fn node_of(producer: Producer) -> NodeId {
    match producer {
        Producer::UiNode(id) => id,
        Producer::Placement(id) => NodeId::placing(id),
    }
}

/// The id of the placement of `scene` nested in the input `input` of the UiNode or the placement
/// `owner`, as [`owned_id`] derives it.
pub fn owned_node_id(owner: NodeId, input: &SlotId, scene: SceneId) -> NodeId {
    // Derived from the value of the owner's id, which an owner of either kind shares.
    NodeId::placing(owned_id(Producer::UiNode(owner), input, scene))
}

impl GraphSource {
    /// What the planner reads `id` as: a placement nested in an input, else a UiNode.
    fn producer_of(&self, id: NodeId) -> Producer {
        match self.nested_at(id) {
            Some(_) => Producer::Placement(id.of_its_placement()),
            None => Producer::UiNode(id),
        }
    }

    /// The placements nested, at any depth, in the UiNode or the placement `holder`.
    pub(super) fn nested_under(&self, holder: NodeId) -> Vec<NodeId> {
        (self.nested.keys().copied())
            .filter(|nested| {
                let mut held_by = self.nested_at(*nested).map(|at| at.holder);
                while let Some(holding) = held_by {
                    if holding == holder {
                        return true;
                    }
                    held_by = self.nested_at(holding).map(|at| at.holder);
                }
                false
            })
            .collect()
    }
}

/// What [`plan_owned_nodes`] reads of a graph: its canvas UiNodes and the placements nested in
/// them, each kind setting no values - the planner reads none.
struct PlanView<'a> {
    source: &'a GraphSource,
    placed: Vec<Placed>,
}

/// A canvas UiNode or a nested placement, as [`PlanView`] holds it.
struct Placed {
    id: Producer,
    kind: UiNodeKind<()>,
    owner: Option<ui_graph::Owner>,
    nested_in: Option<(Producer, SlotId)>,
    enabled: bool,
}

impl<'a> PlanView<'a> {
    fn of(source: &'a GraphSource) -> Self {
        let canvas = (source.nodes()).map(|(id, node)| Placed {
            id: Producer::UiNode(id),
            kind: node.payload.node.kind().with_values(()),
            owner: node.payload.node.owner().cloned(),
            nested_in: None,
            enabled: node.payload.node.enabled(),
        });
        let nested = (source.nested.iter()).filter_map(|(id, at)| {
            let placement = source.nested_placement(&at.path)?;
            Some(Placed {
                id: Producer::Placement(id.of_its_placement()),
                kind: UiNodeKind::Placement(placement.with_values(())),
                owner: None,
                nested_in: Some((source.producer_of(at.holder), at.input.clone())),
                enabled: true,
            })
        });
        Self {
            source,
            placed: canvas.chain(nested).collect(),
        }
    }
}

impl OwnedNodesView for PlanView<'_> {
    type Values = ();

    fn ui_nodes(&self) -> Vec<UiNodeView<'_, ()>> {
        (self.placed.iter())
            .map(|placed| UiNodeView {
                id: placed.id,
                kind: &placed.kind,
                owner: placed.owner.clone(),
                nested_in: (placed.nested_in.as_ref()).map(|(holder, input)| (*holder, input)),
                enabled: placed.enabled,
            })
            .collect()
    }

    fn wired_into(&self, node: Producer, input: &SlotId) -> Option<Producer> {
        let source = self.source;
        let to = InPin {
            node: node_of(node),
            input: input_id(input.as_str()),
        };
        if let Some(from) = source.wired_into.get(&to) {
            return Some(Producer::UiNode(*from));
        }
        let nested = source.nested_in_inputs_of(node_of(node))?.get(input)?;
        Some(Producer::Placement(nested.placement.id))
    }

    fn holds_table(&self, node: Producer, slot: &SlotPath) -> bool {
        let source = self.source;
        let id = node_of(node);
        match source.node(id) {
            Some(node) => node.payload.node.tables().contains_key(slot),
            None => (source.nested_placement_of(id))
                .is_some_and(|placement| placement.values.values.tables.contains_key(slot)),
        }
    }

    fn is_function_argument(&self, node: Producer, input: &SlotId) -> bool {
        let source = self.source;
        let id = node_of(node);
        let derived = match source.node(id) {
            Some(node) => Some(node.payload.derived()),
            None => (source.nested_placement_of(id)).map(|placement| &placement.values.derived),
        };
        derived.is_some_and(|derived| derived.is_function_argument(input))
    }

    fn bridged_wires(&self, _: &Scenes) -> Vec<BridgedWire> {
        self.source.bridged_wires()
    }
}

impl GraphSource {
    /// Its wires plugging through a bridge, as the projection plugs them, at their UiNodes'
    /// placements.
    pub(super) fn bridged_wires(&self) -> Vec<BridgedWire> {
        let source = self;
        (source.plugs.iter())
            .filter_map(|(to, projected)| {
                let bridge = projected.plug.bridge()?;
                let pin = source
                    .node(to.node)?
                    .payload
                    .derived()
                    .input_pin(to.input)?;
                (pin.path.member.is_root()).then_some(BridgedWire {
                    node: to.node,
                    input: pin.path.slot.clone(),
                    bridge,
                })
            })
            .collect()
    }
}

impl Document {
    /// [`Self::converge_owned_nodes_and_tables`] off the undo history: after what changes an
    /// interface outside of a command - a rule reflected, another session's edits merged, a
    /// project opened, an undo or a redo.
    pub(crate) fn converge_owned_nodes_and_tables_unrecorded(
        &mut self,
        library: Option<&SceneLibrary>,
    ) -> Result<()> {
        self.converge_owned_nodes_and_tables(library, &mut |document, edit| {
            document.apply_unrecorded(vec![edit])
        })
    }
}
