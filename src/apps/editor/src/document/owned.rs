//! The UiNodes a graph owns (`ui_graph::UiNode::owner`), which the canvas hides: the functions
//! placed into inputs nothing else is wired into - their defaults, or the scenes the user picks -,
//! and the renderer of a particle scene placing none. The document converges to holding them, and
//! the tables of its UiNodes' inputs, after each command, and after what changes it off the
//! history ([`Document::converge_owned_nodes_and_tables`]).

use super::scene::GraphSource;
use super::{AuthoredId, Document, Edit, PlacedScene, UiNodeKind, input_id, output_id};
use coollab_formats::default_particle_renderer;
use coollab_formats::places_a_function;
use coollab_formats::ui_graph::{
    BridgedWire, ImplicitRenderer, OwnedNode, OwnedNodesView, OwnedPlan, Owner, UiNodeView,
    places_a_renderer, plan_owned_nodes,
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
    pub node: AuthoredId,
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
    /// The UiNode `owner` owns for its input `input`.
    pub fn owned_at(&self, owner: AuthoredId, input: &SlotId) -> Option<AuthoredId> {
        let source = self.graph_source_of(owner)?;
        let owned = *source.owned_by.get(&owner)?.iter().find(|owned| {
            (source.graph.node(**owned))
                .and_then(|node| node.payload.owner()?.fed())
                .is_some_and(|(_, fed)| fed == input)
        })?;
        Some(owned)
    }

    /// The UiNodes the wire into `to` goes through, owned by it, in order
    /// (`ui_graph::Owner::Wire`).
    pub fn bridge_nodes(&self, to: InPin<AuthoredId>) -> Vec<AuthoredId> {
        let Some(source) = self.graph_source_of(to.node) else {
            return Vec::new();
        };
        let Some(slot) = (source.graph.node(to.node))
            .and_then(|node| node.payload.input_pin(to.input))
            .map(|pin| pin.path.slot)
        else {
            return Vec::new();
        };
        let mut steps: Vec<(u8, AuthoredId)> =
            (source.owned_by.get(&to.node).into_iter().flatten())
                .filter_map(|owned| match source.graph.node(*owned)?.payload.owner()? {
                    Owner::Wire { input, hop, .. } if *input == slot => Some((*hop, *owned)),
                    Owner::Wire { .. } | Owner::Input { .. } | Owner::Scene => None,
                })
                .collect();
        steps.sort();
        steps.into_iter().map(|(_, step)| step).collect()
    }

    /// The interface of the entry `node` places, as a scene ([`UiNodeKind::scene_or_rule_entry`]):
    /// what says which of its inputs place a function. A rule's own pins, reflected for its
    /// kernels, keep none of its Brick's carriers. `None` for an intrinsic UiNode, or one not
    /// ready.
    pub fn entry_interface(&self, node: AuthoredId) -> Option<&Arc<Interface>> {
        let entry = self.node(node)?.payload.kind().scene_or_rule_entry()?;
        self.compilable_scenes().interface(entry)
    }

    /// The inputs of `node` taking a function, which a scene is picked for or wired into: those
    /// calling it on each row, then those of the entry it places placing a function
    /// while nothing is wired into them (`coollab_formats::places_a_function`), in place of their
    /// default - none of these while it is not ready.
    pub fn function_inputs(&self, node: AuthoredId) -> Vec<FunctionInput<'_>> {
        let Some(placed) = self.node(node) else {
            return Vec::new();
        };
        let placed = &placed.payload;
        let mut inputs: Vec<FunctionInput> = (placed.inputs_called_on_rows())
            .map(|slot| FunctionInput {
                node,
                slot,
                takes: TakesAFunction::CalledOnEachRow {
                    bound: placed.bound_types(),
                },
            })
            .collect();
        if let Some(holder) = self.entry_interface(node) {
            let dimension = placed.bound_types().dimension();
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
    pub fn function_input(&self, node: AuthoredId, slot: &SlotId) -> Option<FunctionInput<'_>> {
        (self.function_inputs(node).into_iter()).find(|input| input.id() == slot)
    }

    /// The UiNodes `owner` owns, and those they own in turn, outermost first. A cycle of owners
    /// is refused where an owner is set (`Edit::SetOwner`), so the walk ends.
    pub fn owned_descendants(&self, owner: AuthoredId) -> Vec<AuthoredId> {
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

    /// `node` and the UiNodes nested in it in turn, as the functions of their inputs
    /// (`Owner::Input`): what removing it removes with it.
    pub fn nested_in(&self, node: AuthoredId) -> BTreeSet<AuthoredId> {
        let mut nested = BTreeSet::from([node]);
        let Some(source) = self.graph_source_of(node) else {
            return nested;
        };
        let mut owners = vec![node];
        while let Some(owner) = owners.pop() {
            for owned in source.owned_by.get(&owner).into_iter().flatten() {
                let is_nested = (source.graph.node(*owned))
                    .is_some_and(|it| matches!(it.payload.owner(), Some(Owner::Input { .. })));
                if is_nested && nested.insert(*owned) {
                    owners.push(*owned);
                }
            }
        }
        nested
    }

    /// The UiNode the canvas shows `node` inside: the owner of its owner, up to one no UiNode
    /// owns; `node` itself when none owns it, or its scene does (a renderer it places).
    pub fn outermost_owner(&self, node: AuthoredId) -> AuthoredId {
        let mut outermost = node;
        while let Some(owner) = (self.node(outermost))
            .and_then(|it| it.payload.owner())
            .and_then(|owner| owner.node())
        {
            outermost = owner;
        }
        outermost
    }

    /// Whether setting `owner` as the UiNode owning `owned` would make a cycle of owners.
    pub(super) fn makes_a_cycle_of_owners(&self, owned: AuthoredId, owner: AuthoredId) -> bool {
        owner == owned || self.owned_descendants(owned).contains(&owner)
    }

    /// Why each UiNode's defaults cannot be placed, as the convergence found since the last
    /// call: each shown as a status on it. `None` when none ran since.
    pub fn take_default_failures(&mut self) -> Option<BTreeMap<AuthoredId, Error>> {
        self.default_failures.take()
    }

    /// Makes the document hold the UiNodes each graph owns, and no other, and the table of each
    /// Table input of its UiNodes, through `apply`: each owned UiNode whose owner is gone or no
    /// longer reads it, or whose scene is gone, removed with those it owns - its owner then
    /// places its default, or says nothing is picked -, then the defaults of each input nothing
    /// feeds, and a particle scene's renderer while it places none
    /// (`ui_graph::plan_owned_nodes`). With `library`, a project lacking the renderer's copy gets
    /// it first, and an authored scene the copies its image Inputs' default functions resolve to
    /// (`Self::owned_entry_copy_edits`). Run after every command, in its undo entry, and after what changes the document
    /// off the history. A UiNode whose interface is not ready yet gets them once it is. An
    /// internal error where a second plan would still change something.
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
                && !places_a_renderer(source, self.compilable_scenes())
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
    fn edits_converging_owned_nodes(&self) -> Result<(Vec<Edit>, BTreeMap<AuthoredId, Error>)> {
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
            let plan = plan_owned_nodes(source, own_defaults, self.compilable_scenes(), implicit)?;
            failures.extend(plan.errors.iter().cloned());
            edits.extend(plan_edits(source, scene, plan)?);
        }
        Ok((edits, failures))
    }
}

impl Document {
    /// What places `owned`, wired into the input of its owner it is placed into: a scene the user
    /// picks there.
    pub(crate) fn edits_placing_owned(&self, owned: OwnedNode) -> Result<Vec<Edit>> {
        let owner = (owned.owner.node()).internal_context("placing a node no node owns")?;
        let source = (self.graph_source_of(owner))
            .with_internal_context(|| format!("placing a node for node {owner}, gone"))?;
        let scene = (self.scene_of(owner))
            .with_internal_context(|| format!("node {owner} is in no scene"))?;
        let plan = OwnedPlan {
            placed: vec![owned],
            ..OwnedPlan::default()
        };
        plan_edits(source, scene, plan)
    }
}

/// What applies `plan`, of the graph `source` of the scene `scene`: each function of an input
/// nested in its owner, each other owned UiNode placed at its owner.
fn plan_edits(source: &GraphSource, scene: SceneId, plan: OwnedPlan) -> Result<Vec<Edit>> {
    // One nested in another removed goes with it.
    let removed: BTreeSet<AuthoredId> = plan.removed.iter().copied().collect();
    let nested_in_removed = |mut node: AuthoredId| {
        while let Some(Owner::Input { node: owner, .. }) =
            source.graph.node(node).and_then(|it| it.payload.owner())
        {
            if removed.contains(owner) {
                return true;
            }
            node = *owner;
        }
        false
    };
    let mut edits: Vec<Edit> = (plan.removed.into_iter())
        .filter(|node| !nested_in_removed(*node))
        .map(Edit::RemoveNode)
        .collect();
    let mut positions = BTreeMap::new();
    for owned in plan.placed {
        let kind = UiNodeKind::Scene(PlacedScene::new(owned.scene));
        if let (Owner::Input { node, input }, Some(output)) = (&owned.owner, owned.output) {
            edits.push(Edit::AddOwned {
                id: owned.id,
                owner: *node,
                input: input.clone(),
                output: output_id(output.as_str()),
                kind,
                values_set_by_owner: owned.values_set_by_owner,
            });
            continue;
        }
        let pos = match owned.owner.node() {
            Some(owner) => (positions.get(&owner).copied())
                .or_else(|| Some(source.graph.node(owner)?.pos))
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
            owner: Some(owned.owner),
            values_set_by_owner: owned.values_set_by_owner,
        });
    }
    for (node, slot, table) in plan.tables {
        edits.push(Edit::AddNodeTable { node, slot, table });
    }
    Ok(edits)
}

impl OwnedNodesView for GraphSource {
    fn ui_nodes(&self) -> Vec<UiNodeView<'_>> {
        (self.graph.nodes())
            .map(|(id, node)| UiNodeView {
                id,
                kind: node.payload.kind(),
                owner: node.payload.owner(),
                enabled: node.payload.enabled(),
                values_set_by_owner: node.payload.values_set_by_owner(),
            })
            .collect()
    }

    fn wired_into(&self, node: AuthoredId, input: &SlotId) -> Option<AuthoredId> {
        let to = InPin {
            node,
            input: input_id(input.as_str()),
        };
        self.wired_into.get(&to).copied()
    }

    fn holds_table(&self, node: AuthoredId, slot: &SlotPath) -> bool {
        (self.graph.node(node)).is_some_and(|node| node.payload.tables().contains_key(slot))
    }

    fn is_function_argument(&self, node: AuthoredId, input: &SlotId) -> bool {
        (self.graph.node(node)).is_some_and(|node| node.payload.is_function_argument(input))
    }

    // As the projection plugs them, at their UiNodes' placements.
    fn bridged_wires(&self, _: &Scenes) -> Vec<BridgedWire> {
        (self.plugs.iter())
            .filter_map(|(to, projected)| {
                let bridge = projected.plug.bridge()?;
                let pin = self.graph.node(to.node)?.payload.input_pin(to.input)?;
                (pin.path.member.is_root()).then_some(BridgedWire {
                    node: to.node,
                    input: pin.path.slot,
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
