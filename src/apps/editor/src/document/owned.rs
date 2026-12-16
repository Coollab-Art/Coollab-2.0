//! What a graph places itself, which the canvas hides, none of it a UiNode: the functions placed
//! into inputs nothing else is wired into - their defaults, or the scenes the user picks -, each a
//! placement nested in the one whose input it feeds (`scene_format::ScenePlacement::nested`), and
//! what it holds off its canvas ([`HeldAt`]): the renderer of a particle scene placing none, and
//! the steps of a wire's bridge. The document converges to holding them, and the tables of its
//! placements' inputs, after each command, and after what changes it off the history
//! ([`Document::converge_owned_nodes_and_tables`]).

use super::scene::{GraphSource, NestedAt};
use super::{Document, Edit, HeldAt, HolderId, NodeId, StoredKind, input_id, output_id};
use coollab_formats::UiNodeKind;
use coollab_formats::default_particle_renderer;
use coollab_formats::places_a_function;
use coollab_formats::ui_graph::{
    BridgedWire, HeldBy, ImplicitRenderer, NestedToPlace, OwnedNodesView, OwnedPlan, Producer,
    UiNodeView, owned_id, places_a_renderer, plan_owned_nodes,
};
use coollab_scenes::SceneLibrary;
use egui_noodle::InPin;
use scene_format::{SceneId, Scenes};
use slots::{BoundTypes, Dimension, InputSlot, Interface, SlotId, SlotPath};
use std::borrow::Cow;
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

    /// The steps of the bridge the wire into `to` goes through, in order
    /// ([`HeldAt::BridgeStep`]).
    pub fn bridge_steps(&self, to: InPin<NodeId>) -> Vec<NodeId> {
        let Some(source) = self.graph_source_of(to.node) else {
            return Vec::new();
        };
        (source.bridge_steps(to).into_iter())
            .map(|(step, _)| step)
            .collect()
    }

    /// The steps of the bridges of the wires into `node` ([`HeldAt::BridgeStep`]).
    pub fn bridge_steps_into(&self, node: NodeId) -> Vec<NodeId> {
        let Some(source) = self.graph_source_of(node) else {
            return Vec::new();
        };
        (source.held.iter())
            .filter(
                |(_, held)| matches!(held.at, HeldAt::BridgeStep { wire, .. } if wire.node == node),
            )
            .map(|(step, _)| *step)
            .collect()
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
        let held = (root.node()).and_then(|root| Some(self.graph_source_of(root)?.held(root)?.at));
        match held {
            Some(HeldAt::BridgeStep { wire, .. }) => HolderId::Node(wire.node),
            Some(HeldAt::Renderer) | None => root,
        }
    }

    /// Why each UiNode's defaults cannot be placed, as the convergence found since the last
    /// call: each shown as a status on it. `None` when none ran since.
    pub fn take_default_failures(&mut self) -> Option<BTreeMap<NodeId, Error>> {
        self.default_failures.take()
    }

    /// Makes the document hold what each graph places itself, and nothing else, and the table of
    /// each Table input of its placements, through `apply`: each held or nested placement whose
    /// holder is gone or no longer reads it, or whose scene is gone, removed with what it holds -
    /// its holder then places its default, or says nothing is picked -, then the defaults of each
    /// input nothing feeds, a particle scene's renderer while it places none, and the steps of
    /// each wire's bridge (`ui_graph::plan_owned_nodes`). With `library`, a project lacking the renderer's copy gets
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

/// What nests `nested` in the input `input` of `owner` - a UiNode, a Switcher's clip or layer, or
/// a placement nested in turn: a scene the user picks there, or a default.
pub fn nesting_edit(owner: HolderId, input: SlotId, nested: NestedToPlace) -> Edit {
    Edit::AddOwned {
        id: NodeId::placing(nested.id),
        owner,
        input,
        output: output_id(nested.output.as_str()),
        kind: StoredKind::placing_scene(nested.scene),
        values_set_by_owner: nested.values_set_by_owner,
    }
}

/// What applies `plan`, of the graph `source` of the scene `scene`: each function of an input
/// nested in its holder, each placement the graph holds off its canvas held where it goes.
fn plan_edits(source: &GraphSource, scene: SceneId, plan: OwnedPlan) -> Result<Vec<Edit>> {
    // One nested in another removed goes with it.
    let removed: BTreeSet<NodeId> = plan.removed.iter().copied().map(node_of).collect();
    let nested_in_removed = |node: NodeId| {
        let mut holder = source.nested_at(node).and_then(|at| at.holder.node());
        while let Some(held_by) = holder {
            if removed.contains(&held_by) {
                return true;
            }
            holder = source.nested_at(held_by).and_then(|at| at.holder.node());
        }
        false
    };
    let mut edits: Vec<Edit> = (removed.iter().copied())
        .filter(|node| !nested_in_removed(*node))
        .map(Edit::RemoveNode)
        .collect();
    for held in plan.held {
        let at = match held.held_by {
            HeldBy::Scene => HeldAt::Renderer,
            HeldBy::Wire { node, input, hop } => HeldAt::BridgeStep {
                wire: InPin {
                    node,
                    input: input_id(input.as_str()),
                },
                hop,
            },
        };
        edits.push(Edit::AddHeld {
            id: NodeId::placing(held.id),
            scene,
            at,
            kind: StoredKind::placing_scene(held.scene),
        });
    }
    for (owner, input, nested) in plan.nested {
        edits.push(nesting_edit(node_of(owner).into(), input, nested));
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

    /// What holds the placement it holds off its canvas `at`, as the planner reads it: `None` for
    /// a step of a wire into an input its UiNode does not draw yet.
    fn held_by(&self, at: HeldAt) -> Option<HeldBy> {
        Some(match at {
            HeldAt::Renderer => HeldBy::Scene,
            HeldAt::BridgeStep { wire, hop } => HeldBy::Wire {
                node: wire.node,
                input: (self.node(wire.node)?.payload.derived())
                    .input_pin(wire.input)?
                    .path
                    .slot
                    .clone(),
                hop,
            },
        })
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

/// What [`plan_owned_nodes`] reads of a graph: its canvas UiNodes, what it holds off its canvas,
/// and the placements nested in them, each kind setting no values - the planner reads none.
struct PlanView<'a> {
    source: &'a GraphSource,
    placed: Vec<Placed>,
}

/// A canvas UiNode, a held or a nested placement, as [`PlanView`] holds it.
struct Placed {
    id: Producer,
    kind: UiNodeKind<()>,
    held_by: Option<HeldBy>,
    nested_in: Option<(Producer, SlotId)>,
    enabled: bool,
}

impl<'a> PlanView<'a> {
    fn of(source: &'a GraphSource) -> Self {
        let canvas = (source.nodes()).map(|(id, node)| Placed {
            id: Producer::UiNode(id),
            kind: node.payload.node.kind().with_values(()),
            held_by: None,
            nested_in: None,
            enabled: node.payload.node.enabled(),
        });
        let held = (source.held.iter()).filter_map(|(id, held)| {
            Some(Placed {
                id: Producer::Placement(id.of_its_placement()),
                kind: UiNodeKind::Placement(held.placement.with_values(())),
                held_by: Some(source.held_by(held.at)?),
                nested_in: None,
                enabled: true,
            })
        });
        let nested = (source.nested.iter()).filter_map(|(id, at)| {
            let placement = source.nested_placement(&at.path)?;
            Some(Placed {
                id: Producer::Placement(id.of_its_placement()),
                kind: UiNodeKind::Placement(placement.with_values(())),
                held_by: None,
                nested_in: Some((source.producer_of(at.holder.node()?), at.input.clone())),
                enabled: true,
            })
        });
        Self {
            source,
            placed: canvas.chain(held).chain(nested).collect(),
        }
    }
}

impl OwnedNodesView for PlanView<'_> {
    type Values = ();

    fn ui_nodes(&self) -> Vec<UiNodeView<'_, ()>> {
        (self.placed.iter())
            .map(|placed| UiNodeView {
                id: placed.id,
                kind: Cow::Borrowed(&placed.kind),
                held_by: placed.held_by.clone(),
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
            None => (source.placement_off_canvas(id))
                .is_some_and(|placement| placement.values.values.tables.contains_key(slot)),
        }
    }

    fn is_function_argument(&self, node: Producer, input: &SlotId) -> bool {
        let source = self.source;
        let id = node_of(node);
        let derived = match source.node(id) {
            Some(node) => Some(node.payload.derived()),
            None => (source.placement_off_canvas(id)).map(|placement| &placement.values.derived),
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
