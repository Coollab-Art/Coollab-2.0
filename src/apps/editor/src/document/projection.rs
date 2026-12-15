//! How the document's scenes are kept in line with its Loro document: what
//! every commit, import, undo and rollback ends with, from what Loro says it
//! touched. See `242-Projection from Change Events.md`.

use super::compilable::refresh_derived_entries;
use super::events::Touched;
use super::store::{StoredGraph, StoredNode};
use super::{
    AuthoredSceneSpec, AuthoredUiNode, Changes, DerivedEntries, Document, EntryInProject,
    EntrySource, GraphSource, NodeId, SceneId, TableAt, UiNode, UiNodeKind, input_id,
    own_value_input, store,
};
use crate::document::Owner;
use egui_noodle::{InPin, OutPin, OutputId, UnknownNode, Wire};
#[cfg(test)]
use scene_format::EntryMetadata;
#[cfg(test)]
use slots::ResolutionScale;
use slots::{Binding, Interface, SlotPath};
use std::collections::{BTreeMap, BTreeSet};
use table::AuthoredTable;
use utils::{OptionExt, Result, ResultExt, internal_error};

impl Document {
    /// Projects what the Loro events since the last projection touched: the
    /// UiNodes and wires of authored scenes one by one, and the document whole
    /// for what reaches across it - a scene added, removed or changed
    /// itself, an asset (what scenes read from files are derived from), or
    /// what this version doesn't place.
    pub(crate) fn project_touched(&mut self) -> Result<Changes> {
        let touched = self.change_events.take();
        if touched.is_empty() {
            return Ok(Changes::default());
        }
        let projected = if touched.unknown || touched.assets || !touched.scenes.is_empty() {
            self.project()
        } else {
            self.project_nodes_and_wires(&touched)
        };
        let Ok(changes) = projected else {
            // What it did not reach would never be projected again.
            self.change_events.touch_everything();
            return projected;
        };
        // Not for a big document: projecting it from scratch at every commit
        // would make a test of a large paste quadratic again.
        #[cfg(test)]
        if self.projected.len() <= 64 {
            self.verify_projection();
        }
        Ok(changes)
    }

    /// The touched UiNodes and wires of authored scenes, the sessions, the
    /// missing files, the controller mappings and the speed brought in line.
    fn project_nodes_and_wires(&mut self, touched: &Touched) -> Result<Changes> {
        let mut changes = Changes::default();
        if touched.sessions {
            self.sessions = store::sessions(&self.loro)?;
        }
        if touched.missing {
            self.missing = store::missing(&self.loro)?;
        }
        if touched.controller_mappings {
            self.controller_mappings = store::controller_mappings(&self.loro)?;
        }
        if touched.control_readings {
            self.control_readings = store::control_readings(&self.loro)?;
        }
        if touched.playback {
            self.playback_speed = store::playback_speed(&self.loro)?;
        }
        if touched.audio {
            self.audio_source = store::audio_source(&self.loro)?;
        }
        let mut scenes_to_rewire = BTreeSet::new();
        // Their graph changed, but none of their pins: derived again, not
        // rewired.
        let mut scenes_to_derive = BTreeSet::new();
        let mut only_moved = touched.only_nodes();
        for (&scene, nodes) in &touched.nodes {
            for &node in nodes {
                let change = self.project_node(scene, node, &mut changes)?;
                only_moved &= change == NodeChange::Layout;
                match change {
                    NodeChange::Pins => {
                        scenes_to_rewire.insert(scene);
                    }
                    NodeChange::Graph => {
                        scenes_to_derive.insert(scene);
                    }
                    // Nothing it compiles to.
                    NodeChange::Values | NodeChange::Layout => {}
                }
            }
        }
        // Where a UiNode sits means nothing: no cache of what the document
        // means has to derive it again.
        if !only_moved {
            self.revision += 1;
        }
        for (&scene, inputs) in &touched.wires {
            for &input in inputs {
                let stored = store::wire_read(&self.loro, scene, input)?;
                let graph = self.graph_source_mut(scene)?;
                graph.stored_wires.retain(|stored| stored.to != input);
                graph.conversions.remove(&input);
                if let Some((wire, conversion)) = stored {
                    graph.stored_wires.insert(wire);
                    graph
                        .conversions
                        .extend(conversion.map(|conversion| (input, conversion)));
                }
            }
            scenes_to_rewire.insert(scene);
            changes.note_wires(scene);
        }
        // TODO(Serialization) rewire only the touched UiNodes and inputs: this
        // walks every wire of the scene at each commit - each edit of a
        // command commits - so a paste of N UiNodes into a scene of W wires
        // is O(N*W), and `project_plugs` asks `compute_plug` per wire, whose
        // `sources_of` scans the wires again. A paste of 256 UiNodes into 256
        // now takes about 1 s in an optimized build, half here and half in
        // the derive below, which makes the editor bench's `large_graph` fail
        // its freeze check (`paste_and_undo_of_a_large_graph` was budgeted at
        // 165 ms on 2026-11-16).
        for &scene in &scenes_to_rewire {
            self.graph_source_mut(scene)?.project_wires_and_bindings()?;
        }
        for scene in (touched.nodes.keys()).chain(touched.wires.keys()) {
            if let Ok(source) = self.graph_source_mut(*scene) {
                source.refresh_indexes();
            }
        }
        // TODO(Editor) builds the whole `UiGraph` of each scene rewired, to
        // hash it: O(UiNodes + wires) a commit, as the rewiring above.
        scenes_to_derive.extend(scenes_to_rewire);
        self.refresh_authored_scenes(Some(&scenes_to_derive))?;
        for &scene in &touched.table_rows {
            self.project_table(scene)?;
        }
        for &scene in &touched.metadata {
            let metadata = store::metadata(&self.loro, scene)?;
            if let Some(projected) = self.scenes.get_mut(&scene) {
                projected.metadata = metadata;
            }
        }
        // An authored scene's graph, whose interface may have changed, or
        // a scene's metadata.
        scenes_to_derive.extend(&touched.metadata);
        self.refresh_spots(Some(&scenes_to_derive));
        Ok(changes)
    }

    /// The UiNode `id` of the authored scene `scene` brought in line: added,
    /// changed, moved from another scene, or removed. Returns what of the
    /// scene that changed.
    fn project_node(
        &mut self,
        scene: SceneId,
        id: NodeId,
        changes: &mut Changes,
    ) -> Result<NodeChange> {
        let Some(raw) = store::node_read(&self.loro, scene, id)? else {
            if self.scene_of(id) == Some(scene) {
                let removed = self.graph_source_mut(scene)?.remove_canvas_node(id);
                for node in removed {
                    self.forget_node(node, scene);
                    changes.note_node(scene, node);
                }
                return Ok(NodeChange::Pins);
            }
            return Ok(NodeChange::Layout);
        };
        let previous = self.scene_of(id);
        if previous == Some(scene) && self.projected.get(&id) == Some(&raw) {
            return Ok(NodeChange::Layout);
        }
        if let Some(previous) = previous
            && previous != scene
        {
            for node in self.graph_source_mut(previous)?.remove_canvas_node(id) {
                self.forget_node(node, previous);
                changes.note_node(previous, node);
            }
        }
        changes.note_node(scene, id);
        let mut node = store::parse_node(raw.clone())?;
        let nested = take_nested(id, &mut node)?;
        self.projected.insert(id, raw);
        self.scene_of.insert(id, scene);
        let entries = &self.entries;
        let Some((placed_in, graph)) = (self.scenes.get_mut(&scene)).and_then(|scene| {
            let placed_in = scene.authored_spec()?;
            Some((placed_in, scene.source.graph_source_mut()?))
        }) else {
            return Err(internal_error!("node {id} is in {scene}, not a graph"));
        };
        let (change, tables_changed) = graph.set_node(id, node, (entries, placed_in))?;
        let nested = graph.set_nested(id, nested, (entries, placed_in))?;
        let change = match change {
            change if previous == Some(scene) => change,
            _ => NodeChange::Pins,
        };
        self.note_node_tables(id, tables_changed);
        // Its interface is read again only with its pins.
        if change == NodeChange::Pins {
            self.interfaces_read.insert(id);
        }
        Ok(self.note_nested(scene, nested, changes).most_with(change))
    }

    /// The authored table `scene` read again, its rows edited: its columns
    /// change only with the scene, read whole again.
    fn project_table(&mut self, scene: SceneId) -> Result<()> {
        let Some(table) = store::read_table(&self.loro, scene)? else {
            return Ok(()); // Gone: the scene's own change projects that.
        };
        self.note_table(scene, &table);
        if let Some(projected) = self.scenes.get_mut(&scene) {
            projected.source = EntrySource::AuthoredTable(table);
        }
        Ok(())
    }

    /// Notes that the table `scene` changed when `table` is not what it held.
    fn note_table(&mut self, scene: SceneId, table: &AuthoredTable) {
        if self.scenes.get(&scene).and_then(|scene| scene.table()) != Some(table) {
            self.table_changed_at
                .insert(TableAt::Scene(scene), self.revision);
        }
    }

    /// Notes that the tables the UiNode `node` holds for the inputs `slots` changed.
    fn note_node_tables(&mut self, node: NodeId, slots: BTreeSet<SlotPath>) {
        for slot in slots {
            let table = TableAt::NodeInput { node, slot };
            self.table_changed_at.insert(table, self.revision);
        }
    }

    fn graph_source_mut(&mut self, scene: SceneId) -> Result<&mut GraphSource> {
        (self.scenes.get_mut(&scene))
            .and_then(|scene| scene.source.graph_source_mut())
            .with_internal_context(|| {
                format!("scene {scene} is not a graph the document projected")
            })
    }

    /// Brings the scenes in line with the Loro document read whole, changing
    /// only what differs so the graphs' revisions only move for a real
    /// change. A copy whose source or assets changed is
    /// derived again, and the UiNodes placing it read their pins anew; then
    /// each authored scene, from its graph (`Self::refresh_authored_scenes`).
    pub(super) fn project(&mut self) -> Result<Changes> {
        let mut changes = Changes::default();
        self.revision += 1;
        let stored = store::scenes(&self.loro)?;
        self.assets = store::assets(&self.loro)?;
        self.sessions = store::sessions(&self.loro)?;
        self.missing = store::missing(&self.loro)?;
        self.controller_mappings = store::controller_mappings(&self.loro)?;
        self.control_readings = store::control_readings(&self.loro)?;
        self.playback_speed = store::playback_speed(&self.loro)?;
        self.audio_source = store::audio_source(&self.loro)?;

        let changed_scenes = refresh_derived_entries(&mut self.entries, &stored, &self.assets);

        let gone: Vec<SceneId> = self
            .scenes
            .keys()
            .copied()
            .filter(|id| !stored.contains_key(id))
            .collect();
        for id in gone {
            if let Some(scene) = self.scenes.remove(&id) {
                self.forget_graph(id, &scene);
            }
            changes.scenes.insert(id);
        }
        // A UiNode's are forgotten with it (`Self::forget_node`).
        let scene_of = &self.scene_of;
        self.table_changed_at.retain(|table, _| match table {
            TableAt::Scene(id) => stored.get(id).is_some_and(|scene| scene.table().is_some()),
            TableAt::NodeInput { node, .. } => {
                (scene_of.get(node)).is_some_and(|scene| stored.contains_key(scene))
            }
        });
        // A UiNode now in another scene leaves the one it was in first.
        for (scene_id, scene) in &stored {
            let Some(graph) = scene.graph_source() else {
                continue;
            };
            for node in graph.nodes.keys() {
                if let Some(previous) = self.scene_of(*node)
                    && previous != *scene_id
                {
                    if let Some(previous_scene) = (self.scenes.get_mut(&previous))
                        .and_then(|scene| scene.source.graph_source_mut())
                    {
                        previous_scene.remove_node(*node);
                    }
                    self.forget_node(*node, previous);
                }
            }
        }

        for (id, stored_scene) in stored {
            let EntryInProject {
                name,
                folder,
                metadata,
                origin,
                dependencies,
                source,
            } = stored_scene;
            let renamed = self
                .scenes
                .get(&id)
                .is_some_and(|previous| previous.name != name);
            let source = match source {
                EntrySource::Copy(source) => EntrySource::Copy(source),
                EntrySource::AuthoredTable(table) => {
                    self.note_table(id, &table);
                    EntrySource::AuthoredTable(table)
                }
                EntrySource::Graph(graph) => {
                    let spec = AuthoredSceneSpec::Graph;
                    let projected =
                        self.project_graph((id, spec), graph, &mut changes, &changed_scenes)?;
                    EntrySource::Graph(projected)
                }
                EntrySource::Particles { graph, settings } => {
                    let spec = AuthoredSceneSpec::Particles(settings);
                    let projected =
                        self.project_graph((id, spec), graph, &mut changes, &changed_scenes)?;
                    EntrySource::Particles {
                        graph: projected,
                        settings,
                    }
                }
            };
            if renamed && source.graph_source().is_some() {
                changes.scenes.insert(id);
            }
            self.scenes.insert(
                id,
                EntryInProject {
                    name,
                    folder,
                    metadata,
                    origin,
                    dependencies,
                    source,
                },
            );
        }
        for scene in self.scenes.values_mut() {
            if let Some(source) = scene.source.graph_source_mut() {
                source.refresh_indexes();
            }
        }
        self.refresh_authored_scenes(None)?;
        self.refresh_spots(None);
        Ok(changes)
    }

    /// The authored scene `id`, such as `spec` says, brought in line with
    /// `stored`: the graph it was, changed only where it differs.
    fn project_graph(
        &mut self,
        (id, spec): (SceneId, AuthoredSceneSpec),
        stored: StoredGraph,
        changes: &mut Changes,
        changed_scenes: &BTreeSet<SceneId>,
    ) -> Result<GraphSource> {
        let mut scene = match self.scenes.remove(&id).map(|scene| scene.source) {
            Some(EntrySource::Graph(scene) | EntrySource::Particles { graph: scene, .. }) => scene,
            _ => {
                changes.scenes.insert(id);
                GraphSource::new(stored.order, stored.resolution_scale)
            }
        };
        if scene.order != stored.order {
            scene.order = stored.order;
            changes.scenes.insert(id);
        }
        if scene.resolution_scale != stored.resolution_scale {
            scene.resolution_scale = stored.resolution_scale;
            changes.scenes.insert(id);
        }
        // The UiNodes of the canvas no longer stored, with those nested in them.
        let gone: Vec<NodeId> = (scene.graph.nodes().map(|(node, _)| node))
            .filter(|node| !scene.is_nested(*node) && !stored.nodes.contains_key(node))
            .collect();
        for node in gone {
            for removed in scene.remove_canvas_node(node) {
                self.forget_node(removed, id);
                changes.note_node(id, removed);
            }
        }
        for (node_id, raw) in stored.nodes {
            if self.projected.get(&node_id) == Some(&raw) {
                continue;
            }
            changes.note_node(id, node_id);
            let mut node = store::parse_node(raw.clone())?;
            let nested = take_nested(node_id, &mut node)?;
            self.projected.insert(node_id, raw);
            self.scene_of.insert(node_id, id);
            let (_, tables_changed) = scene.set_node(node_id, node, (&self.entries, spec))?;
            let nested = scene.set_nested(node_id, nested, (&self.entries, spec))?;
            self.note_node_tables(node_id, tables_changed);
            self.interfaces_read.insert(node_id);
            self.note_nested(id, nested, changes);
        }
        // Pins read from the project's scenes: a UiNode the document brought or
        // changed, and a UiNode whose scene, or a scene its role inputs place,
        // changed - an update, a file relinked, a hot reload.
        let entries = &self.entries;
        for (node_id, node) in scene.graph.nodes_mut() {
            let scene_changed = (self.entries_shaping_pins_of(&node.payload).iter())
                .any(|entry| changed_scenes.contains(entry));
            if scene_changed && let Some(derived) = scene.derived.get_mut(&node_id) {
                node.payload
                    .refresh_from_entries(derived, entries, node_id, spec);
                self.interfaces_read.insert(node_id);
            }
        }
        if scene.stored_wires != stored.wires || scene.conversions != stored.conversions {
            changes.note_wires(id);
        }
        scene.stored_wires = stored.wires;
        scene.conversions = stored.conversions;
        scene.project_wires_and_bindings()?;
        Ok(scene)
    }

    /// Forgets the UiNodes of `scene`, gone, if it was a graph.
    fn forget_graph(&mut self, id: SceneId, scene: &EntryInProject) {
        if let Some(graph) = scene.graph_source() {
            for (node, _) in graph.graph.nodes() {
                self.forget_node(node, id);
            }
        }
    }

    /// Notes in `changes`, and in what the document derives, what [`GraphSource::set_nested`]
    /// did: what of the scene it changed.
    fn note_nested(
        &mut self,
        scene: SceneId,
        nested: NestedSet,
        changes: &mut Changes,
    ) -> NodeChange {
        for (node, tables) in nested.set {
            self.scene_of.insert(node, scene);
            self.interfaces_read.insert(node);
            self.note_node_tables(node, tables);
            changes.note_node(scene, node);
        }
        for node in nested.removed {
            self.forget_node(node, scene);
            changes.note_node(scene, node);
        }
        if nested.wires_changed {
            changes.note_wires(scene);
        }
        nested.change
    }

    fn forget_node(&mut self, node: NodeId, scene: SceneId) {
        self.table_changed_at.retain(|table, _| {
            !matches!(table, TableAt::NodeInput { node: held_by, .. } if *held_by == node)
        });
        self.interfaces_read.insert(node);
        self.projected.remove(&node);
        if self.scene_of.get(&node) == Some(&scene) {
            self.scene_of.remove(&node);
        }
    }
}

/// An authored scene's wires, shown and stored, and their conversions, for a
/// test to compare.
#[cfg(test)]
type SceneWires = (
    SceneId,
    Vec<Wire<NodeId>>,
    BTreeSet<Wire<NodeId>>,
    BTreeMap<InPin<NodeId>, slots::Conversion>,
);

/// An authored scene's UiNodes as shown, for a test to compare: their position,
/// what they place, their slot values and split pins, whether their pins are
/// known.
#[cfg(test)]
type SceneNodes = (
    SceneId,
    Vec<(NodeId, egui::Pos2, super::UiNodeKind, String, bool)>,
);

/// A scene's own fields, for a test to compare: its name, folder and
/// metadata, and a graph's order and resolution scale.
#[cfg(test)]
type SceneFields = (
    SceneId,
    String,
    Option<String>,
    EntryMetadata,
    Option<(f64, ResolutionScale)>,
);

#[cfg(test)]
impl Document {
    /// Fails when the projection differs from the Loro document projected
    /// from scratch: what every commit, import, undo and rollback of every
    /// test checks.
    fn verify_projection(&self) {
        let fresh = Document::from_loro(self.loro.fork(), self.entries.clone()).unwrap();
        assert_eq!(self.projected, fresh.projected, "nodes differ");
        assert_eq!(self.scene_of, fresh.scene_of, "scenes of nodes differ");
        let wires = |document: &Document| -> Vec<SceneWires> {
            document
                .scenes
                .iter()
                .filter_map(|(id, scene)| {
                    let graph = scene.graph_source()?;
                    let mut shown = graph.graph.wires().to_vec();
                    shown.sort();
                    Some((
                        *id,
                        shown,
                        graph.stored_wires.clone(),
                        graph.conversions.clone(),
                    ))
                })
                .collect()
        };
        assert_eq!(wires(self), wires(&fresh), "wires differ");
        let nodes = |document: &Document| -> Vec<SceneNodes> {
            document
                .scenes
                .iter()
                .filter_map(|(id, scene)| {
                    let graph = scene.graph_source()?;
                    let nodes = graph
                        .nodes()
                        .map(|(node, shown)| {
                            let payload = shown.payload;
                            let slot_values_and_split_pins = format!(
                                "{:?} {:?} {:?} {} {:?} {:?}",
                                payload.slot_values(),
                                payload.split_pins,
                                payload.derived.binding(),
                                payload.enabled,
                                payload.filter,
                                payload.quality()
                            );
                            let has_interface = payload.interface().is_some();
                            (
                                node,
                                shown.pos,
                                payload.kind.clone(),
                                slot_values_and_split_pins,
                                has_interface,
                            )
                        })
                        .collect();
                    Some((*id, nodes))
                })
                .collect()
        };
        assert_eq!(nodes(self), nodes(&fresh), "graph nodes differ");
        let scenes = |document: &Document| -> Vec<SceneFields> {
            document
                .scenes
                .iter()
                .map(|(id, scene)| {
                    let order =
                        (scene.graph_source()).map(|graph| (graph.order, graph.resolution_scale));
                    (
                        *id,
                        scene.name.clone(),
                        scene.folder.clone(),
                        scene.metadata.clone(),
                        order,
                    )
                })
                .collect()
        };
        assert_eq!(scenes(self), scenes(&fresh), "scenes differ");
        let tables = |document: &Document| -> Vec<(TableAt, AuthoredTable)> {
            document
                .tables()
                .map(|(_, table, at)| (at.into_owned(), table.clone()))
                .collect()
        };
        assert_eq!(tables(self), tables(&fresh), "tables differ");
        assert_eq!(self.assets, fresh.assets, "assets differ");
        assert_eq!(self.sessions, fresh.sessions, "sessions differ");
        assert_eq!(self.missing, fresh.missing, "missing files differ");
        assert_eq!(
            self.controller_mappings, fresh.controller_mappings,
            "controller mappings differ"
        );
        assert_eq!(
            self.control_readings, fresh.control_readings,
            "control readings differ"
        );
        assert_eq!(self.playback_speed, fresh.playback_speed, "speeds differ");
        assert_eq!(
            self.audio_source, fresh.audio_source,
            "audio sources differ"
        );
    }
}

/// What [`GraphSource::set_nested`] did: the UiNodes it set, each with the tables of its inputs
/// that changed, those it removed, whether the wires it holds by nesting them changed, and what of
/// the scene that changed.
struct NestedSet {
    set: Vec<(NodeId, BTreeSet<SlotPath>)>,
    removed: Vec<NodeId>,
    wires_changed: bool,
    change: NodeChange,
}

/// The UiNodes nested in `owner`, the canvas UiNode `node` or one nested in it, taken out of it,
/// each where its outermost owner is, owned by `owner` through the input it is held under, with the
/// wire it is held by: those nested in them after them.
fn take_nested(
    owner: NodeId,
    node: &mut StoredNode,
) -> Result<Vec<(NodeId, StoredNode, Wire<NodeId>)>> {
    let mut nested = Vec::new();
    for (input, owned) in std::mem::take(&mut node.owned) {
        let mut child = owned.node;
        child.pos = node.pos;
        let output = (owned.output.parse())
            .with_internal_context(|| format!("node {} holds no output id", owned.id))?;
        let wire = Wire {
            from: OutPin {
                node: owned.id,
                output: OutputId(output),
            },
            to: InPin {
                node: owner,
                input: input_id(input.as_str()),
            },
        };
        child.owner = Some(Owner::Input { node: owner, input });
        let deeper = take_nested(owned.id, &mut child)?;
        nested.push((owned.id, child, wire));
        nested.extend(deeper);
    }
    Ok(nested)
}

impl GraphSource {
    /// Whether `node` is nested in a UiNode of the canvas.
    fn is_nested(&self, node: NodeId) -> bool {
        self.owned_wires.contains_key(&node)
    }

    /// Removes the UiNode `node` of the canvas, and those nested in it: those removed.
    fn remove_canvas_node(&mut self, node: NodeId) -> Vec<NodeId> {
        let mut removed = vec![node];
        removed.extend(self.nested.remove(&node).unwrap_or_default());
        for node in &removed {
            self.remove_node(*node);
            self.owned_wires.remove(node);
        }
        removed
    }

    /// The UiNodes `nested` in the UiNode `top` of the canvas made those the graph holds for it,
    /// each with the wire it is held by: those it held and no longer does removed.
    fn set_nested(
        &mut self,
        top: NodeId,
        nested: Vec<(NodeId, StoredNode, Wire<NodeId>)>,
        context: (&DerivedEntries, AuthoredSceneSpec),
    ) -> Result<NestedSet> {
        let mut result = NestedSet {
            set: Vec::new(),
            removed: Vec::new(),
            wires_changed: false,
            change: NodeChange::Layout,
        };
        let held = self.nested.remove(&top).unwrap_or_default();
        let ids: Vec<NodeId> = nested.iter().map(|(id, _, _)| *id).collect();
        for gone in held.into_iter().filter(|node| !ids.contains(node)) {
            self.remove_node(gone);
            self.owned_wires.remove(&gone);
            result.removed.push(gone);
            result.wires_changed = true;
            result.change = NodeChange::Pins;
        }
        for (id, node, wire) in nested {
            let (change, tables) = self.set_node(id, node, context)?;
            if self.owned_wires.insert(id, wire) != Some(wire) {
                result.wires_changed = true;
                result.change = NodeChange::Pins;
            }
            result.change = result.change.most_with(change);
            result.set.push((id, tables));
        }
        if !ids.is_empty() {
            self.nested.insert(top, ids);
        }
        Ok(result)
    }
}

/// What of an authored scene a UiNode the projection set changed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeChange {
    /// Its pins, so the wires the scene shows: rewired, then derived again.
    Pins,
    /// What its graph compiles to, or what only its graph's interface reads
    /// (the default set on an Input), none of its pins: derived again.
    Graph,
    /// Nothing its graph reads: a slot value, a Value's value.
    Values,
    /// Nothing it means: where it sits, or nothing at all.
    Layout,
}

impl NodeChange {
    /// The most of the scene `self` and `other` change together.
    fn most_with(self, other: NodeChange) -> NodeChange {
        let rank = |change: NodeChange| match change {
            NodeChange::Pins => 3,
            NodeChange::Graph => 2,
            NodeChange::Values => 1,
            NodeChange::Layout => 0,
        };
        if rank(other) > rank(self) {
            other
        } else {
            self
        }
    }
}

/// What the pins of a UiNode of `kind` come from. For one placing a scene: that scene, and what
/// it places it as (a pack's pins are a rule's). Else its own interface
/// (`UiNodeKind::own_interface`), `None` for a kind whose pins cannot be drawn.
fn pins_of(
    kind: &UiNodeKind,
) -> (
    Option<(SceneId, coollab_formats::Placing)>,
    Option<Interface>,
) {
    let placed =
        (kind.placement()).map(|placement| (placement.scene_id(), placement.placed.clone()));
    (placed, kind.own_interface().and_then(Result::ok))
}

impl GraphSource {
    /// Adds the UiNode `id` as the document stores it, or changes it to that:
    /// its interface is dropped, to be read again, when what its pins come
    /// from changed. Returns what of its graph that changed: its pins when
    /// it is new, places another scene, declares other pins of its own or
    /// splits other inputs; the graph alone when only what its kind
    /// compiles to did (`UiNodeKind::compile_hash`), or what only its
    /// graph's interface reads, an Input's default among it
    /// (`UiNodeKind::interface_only_hash`); else its values, or only where it sits.
    /// A UiNode new or placing something else reads its pins at once, from `entries`, as placed in
    /// a scene such as `placed_in`.
    fn set_node(
        &mut self,
        id: NodeId,
        mut node: StoredNode,
        (entries, placed_in): (&DerivedEntries, AuthoredSceneSpec),
    ) -> Result<(NodeChange, BTreeSet<SlotPath>)> {
        let split_pins = node.split_pins()?;
        let tables = node.take_tables()?;
        let none_held = BTreeMap::new();
        let held = (self.graph.node(id)).map_or(&none_held, |existing| existing.payload.tables());
        let changed_tables = (tables.keys().chain(held.keys()))
            .filter(|slot| tables.get(*slot) != held.get(*slot))
            .cloned()
            .collect::<BTreeSet<_>>();
        let pos = node.pos;
        let authored = AuthoredUiNode {
            kind: node.kind,
            slot_values: node.slot_values,
            split_pins,
            tables,
            enabled: node.enabled,
            filter: node.filter,
            quality: node.quality,
            owner: node.owner,
            values_set_by_owner: node.values_set_by_owner,
        };
        Ok(match self.graph.node_mut(id) {
            Some(existing) => {
                let derived = (self.derived.get_mut(&id)).with_internal_context(|| {
                    format!("node {id} was projected without its pins")
                })?;
                // Its label is derived from the entries, read again when its pins are.
                let label = existing.payload.label(id).into_owned();
                let UiNode {
                    kind,
                    own_values,
                    split_pins,
                    enabled,
                    filter,
                    owner,
                } = authored.into_ui_node(id, label);
                let slot_values = match kind.placement() {
                    Some(placement) => &placement.values.slot_values,
                    None => &own_values,
                };
                let pins_changed = pins_of(&existing.payload.kind) != pins_of(&kind);
                // A placement's quality and the values its owner sets on it are compiled too.
                let compiled_changed = existing.payload.kind.compile_hash() != kind.compile_hash();
                let interface_changed = existing
                    .payload
                    .kind
                    .interface_only_hash(existing.payload.slot_value(own_value_input()))
                    != kind.interface_only_hash(own_values.get(&own_value_input()));
                // What its compile-time inputs take is compiled: read through
                // the pins it has now, which change only with `Pins`.
                let compile_time_changed = derived
                    .compile_time_values_of(existing.payload.slot_values())
                    != derived.compile_time_values_of(slot_values);
                let change = match (
                    pins_changed || existing.payload.split_pins != split_pins,
                    compiled_changed
                        || interface_changed
                        || compile_time_changed
                        || existing.payload.enabled != enabled
                        || existing.payload.filter != filter
                        || existing.payload.owner != owner,
                ) {
                    (true, _) => NodeChange::Pins,
                    (false, true) => NodeChange::Graph,
                    // A table it holds is read by its version, as a value is.
                    (false, false)
                        if existing.payload.kind != kind
                            || existing.payload.own_values != own_values
                            || !changed_tables.is_empty() =>
                    {
                        NodeChange::Values
                    }
                    (false, false) => NodeChange::Layout,
                };
                existing.payload.kind = kind;
                existing.payload.own_values = own_values;
                existing.payload.split_pins = split_pins;
                existing.payload.enabled = enabled;
                existing.payload.filter = filter;
                existing.payload.owner = owner;
                if pins_changed {
                    existing
                        .payload
                        .refresh_from_entries(derived, entries, id, placed_in);
                }
                if existing.pos != pos {
                    self.graph.set_pos(id, pos);
                }
                (change, changed_tables)
            }
            None => {
                self.add_node(id, UiNode::new(entries, authored, id, placed_in), pos)?;
                (NodeChange::Pins, changed_tables)
            }
        })
    }

    /// [`Self::project_wires`], then each UiNode's placement derived from
    /// what is wired into it, again until both settle: a wire from a member
    /// of a generic output only shows once its UiNode is bound. Then what
    /// each wire takes to plug.
    pub(super) fn project_wires_and_bindings(&mut self) -> Result<()> {
        self.project_wires()?;
        let order = self.dependency_order();
        // Each round settles at least one more UiNode down a chain.
        for _ in 0..=order.len() {
            if !self.project_bindings(&order) {
                self.project_plugs();
                return Ok(());
            }
            self.project_wires()?;
        }
        Err(internal_error!(
            "the bindings of a graph's generic inputs do not settle"
        ))
    }

    /// Each UiNode's placement (`Interface::binding`, which the compile places it by) derived
    /// from the types and encodings of the outputs wired into it, producers first, so a chain of
    /// UiNodes keeping "the same Table" carries its types through - and from the function each
    /// unwired picker places (`DerivedPins::picker_defaults`): a lone Outline outlines a Disk, a shape.
    /// A wired input whose producer's type is not known yet stays unbound rather than taking its
    /// picker default: what it reads is the wire's. One that does not place - a generic input wired
    /// nothing, or what it does not take - is left unbound, showing the types it declares: the
    /// compile says why. Returns whether a placement changed. `order` is
    /// [`Self::dependency_order`].
    fn project_bindings(&mut self, order: &[NodeId]) -> bool {
        let mut rebound = false;
        for &id in order {
            let Some(derived) = self.derived(id) else {
                continue;
            };
            let binding = match derived.interface() {
                Some(interface) => interface
                    .binding(derived.rule_dimension(), |slot| {
                        match self.source_of(id, slot) {
                            Some(_) => self.wired_arriving(id, slot),
                            None => derived.picker_defaults.get(slot).cloned(),
                        }
                    })
                    .unwrap_or_else(|_| interface.unbound_binding()),
                None => Binding::default(),
            };
            if let Some(derived) = self.derived.get_mut(&id) {
                rebound |= derived.set_binding(binding);
            }
        }
        rebound
    }

    /// Every UiNode, each after those wired into it by the wires the
    /// document holds, shown or not - so it holds while placements settle;
    /// a cycle is cut where the walk first meets it.
    fn dependency_order(&self) -> Vec<NodeId> {
        let mut producers: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for wire in self.held_wires() {
            producers
                .entry(wire.to.node)
                .or_default()
                .push(wire.from.node);
        }
        let (order, _) = utils::producers_first(self.graph.nodes().map(|(id, _)| id), |id| {
            producers.get(&id).cloned().unwrap_or_default()
        });
        order
    }

    /// Shows the wires the document holds, less those whose UiNodes are gone
    /// (one deleted by a teammate while another wired it) and those into or
    /// out of a pin the UiNode no longer draws: its scene lost it, or it is a
    /// member of a pin recomposed since. A UiNode whose pins are not known yet
    /// keeps its wires: nothing is known about its pins.
    fn project_wires(&mut self) -> Result<()> {
        let shown: BTreeSet<Wire<NodeId>> = self
            .held_wires()
            .filter(|wire| {
                let (Some(from), Some(to)) = (self.node(wire.from.node), self.node(wire.to.node))
                else {
                    return false;
                };
                (from.payload.interface().is_none()
                    || from.payload.output_pin(wire.from.output).is_some())
                    && (to.payload.interface().is_none()
                        || to.payload.input_pin(wire.to.input).is_some())
            })
            .collect();
        let current: BTreeSet<Wire<NodeId>> = self.graph.wires().iter().copied().collect();
        for wire in current.difference(&shown) {
            self.graph.disconnect(*wire);
        }
        for wire in shown.difference(&current) {
            self.graph.connect(*wire).map_err(|UnknownNode(node)| {
                internal_error!("a wire was projected onto the missing node {node}")
            })?;
        }
        Ok(())
    }
}
