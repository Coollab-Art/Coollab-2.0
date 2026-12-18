//! How the document's scenes are kept in line with its Loro document: what
//! every commit, import, undo and rollback ends with, from what Loro says it
//! touched. See `242-Projection from Change Events.md`.

use super::compilable::refresh_derived_entries;
use super::derived::{refresh_one_placement, refresh_placement};
use super::events::{Touched, TouchedSwitcher};
use super::owned::feeding_output;
use super::store::{StoredGraph, StoredHeld, StoredNode, StoredOwned};
use super::switcher::{SwitcherRead, SwitcherSource};
use super::{
    AuthoredSceneSpec, AuthoredUiNode, Changes, Derived, DerivedEntries, Document, EntryInProject,
    EntrySource, GraphSource, HeldBy, HeldPlacement, HolderId, NestedAt, NestedPath,
    NestedPlacement, NodeId, Placement, PlacementValues, ProjectedNode, SceneId, TableAt, UiNode,
    UiNodeKind, own_value_input, store,
};
use coollab_formats::{FedInput, Placing};
use egui::Pos2;
use egui_noodle::{InPin, OutputId, UnknownNode, Wire};
#[cfg(test)]
use scene_format::EntryMetadata;
use scene_format::ScenePlacementId;
#[cfg(test)]
use slots::ResolutionScale;
use slots::{Arriving, Binding, Interface, SlotId, SlotPath};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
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
                let Some(change) = self.project_node(scene, node, &mut changes)? else {
                    let mut whole = self.project()?;
                    whole.extend(changes);
                    return Ok(whole);
                };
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
        for (&scene, switcher) in &touched.switchers {
            let Some(change) = self.project_touched_switcher(scene, switcher, &mut changes)? else {
                let mut whole = self.project()?;
                whole.extend(changes);
                return Ok(whole);
            };
            // A change of its values alone derives nothing again: the runtime reads them, as a
            // UiNode's.
            if change >= NodeChange::Graph {
                scenes_to_derive.insert(scene);
            }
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
        // A wire added or removed adds or removes its bridge.
        let held_scenes: BTreeSet<SceneId> =
            (touched.held.iter().chain(touched.wires.keys()).copied()).collect();
        for scene in held_scenes {
            let mut stored = store::held_read(&self.loro, scene)?;
            // A document of format 14 or older keeps its held placements among the UiNodes of
            // its canvas, so they are read from there; removing one touches a UiNode, which
            // projects the whole document, so none is left behind here.
            let older: Vec<(NodeId, HeldBy<InPin<NodeId>>)> =
                (self.graph_source_mut(scene)?.held.iter())
                    .filter(|(_, held)| held.of_an_older_format)
                    .map(|(id, held)| (*id, held.held_by))
                    .collect();
            for (id, held_by) in older {
                if let Some(raw) = store::node_read(&self.loro, scene, id)? {
                    let held = StoredHeld::of_an_older_format(held_by, raw);
                    stored.entry(id).or_insert(held);
                }
            }
            match self.project_held(scene, stored, &BTreeSet::new(), &mut changes)? {
                NodeChange::Pins => {
                    scenes_to_rewire.insert(scene);
                }
                NodeChange::Graph => {
                    scenes_to_derive.insert(scene);
                }
                NodeChange::Values | NodeChange::Layout => {}
            }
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
    ) -> Result<Option<NodeChange>> {
        let raw = store::node_read(&self.loro, scene, id)?;
        if self.needs_whole_projection(scene, id, raw.as_ref()) {
            return Ok(None);
        }
        let Some(raw) = raw else {
            if self.scene_of(id) == Some(scene) {
                let removed = self.graph_source_mut(scene)?.remove_canvas_node(id);
                for node in removed {
                    self.forget_holder(node, scene);
                    changes.note_node(scene, node);
                }
                return Ok(Some(NodeChange::Pins));
            }
            return Ok(Some(NodeChange::Layout));
        };
        let previous = self.scene_of(id);
        if previous == Some(scene) && self.projected.get(&id) == Some(&raw) {
            return Ok(Some(NodeChange::Layout));
        }
        if let Some(previous) = previous
            && previous != scene
        {
            for node in self.graph_source_mut(previous)?.remove_canvas_node(id) {
                self.forget_holder(node, previous);
                changes.note_node(previous, node);
            }
        }
        let node = store::parse_node(raw.clone())?;
        changes.note_node(scene, id);
        self.projected.insert(id, raw);
        self.scene_of.insert(id.into(), scene);
        let entries = &self.entries;
        let Some((placed_in, graph)) = (self.scenes.get_mut(&scene)).and_then(|scene| {
            let placed_in = scene.authored_spec()?;
            Some((placed_in, scene.source.graph_source_mut()?))
        }) else {
            return Err(internal_error!("node {id} is in {scene}, not a graph"));
        };
        let outcome = graph.set_node(id, node, (entries, placed_in))?;
        let change = match outcome.change {
            change if previous == Some(scene) => change,
            _ => NodeChange::Pins,
        };
        // Its interface is read again only with its pins.
        if change == NodeChange::Pins {
            self.interfaces_read.insert(id);
        }
        self.note_node_outcome(scene, outcome, changes);
        Ok(Some(change))
    }

    /// The Switcher `scene` brought in line with what `touched` says changed of it: its clips and
    /// its layers touched read again, or all of it once its columns were. Returns what of it
    /// changed; `None` when the projection holds no such Switcher, for the whole document to be
    /// read again.
    fn project_touched_switcher(
        &mut self,
        scene: SceneId,
        touched: &TouchedSwitcher,
        changes: &mut Changes,
    ) -> Result<Option<NodeChange>> {
        let Some(source) =
            (self.scenes.get_mut(&scene)).and_then(|scene| scene.source.switcher_source_mut())
        else {
            return Ok(None);
        };
        let previous = std::mem::replace(source, SwitcherSource::empty());
        let read = if touched.columns {
            SwitcherRead::Whole(store::switcher_read(&self.loro, scene)?)
        } else {
            let holders = (touched.holders.iter())
                .map(|holder| {
                    Ok((
                        *holder,
                        store::switcher_holder_read(&self.loro, scene, *holder)?,
                    ))
                })
                .collect::<Result<_>>()?;
            SwitcherRead::Holders(holders)
        };
        let unchanged = BTreeSet::new();
        let (projected, change) =
            self.project_switcher(scene, Some(previous), read, &unchanged, changes)?;
        if let Some(source) =
            (self.scenes.get_mut(&scene)).and_then(|scene| scene.source.switcher_source_mut())
        {
            *source = projected;
        }
        Ok(Some(change))
    }

    /// Whether the UiNode `id` the document stores as `raw` in `scene` takes the whole document
    /// read again to project: what a document of format 13 or older stores of a placement nested
    /// in an input, or of format 14 or older of one held off the canvas, is read whole
    /// (`store::nest_flat_owned`, `store::nest_flat_held`).
    fn needs_whole_projection(
        &self,
        scene: SceneId,
        id: NodeId,
        raw: Option<&serde_json::Value>,
    ) -> bool {
        let older_nesting = (self.scenes.get(&scene))
            .and_then(|scene| scene.graph_source())
            .is_some_and(|graph| {
                graph.holds_an_older_nesting()
                    || graph.nested_at(id).is_some()
                    || graph.held(id).is_some()
            });
        older_nesting || raw.and_then(store::owner_of).is_some()
    }

    /// What the graph `scene` holds off its canvas brought in line with `stored`, what the
    /// document stores of it ([`GraphSource::set_held`]). Returns what of the scene changed.
    fn project_held(
        &mut self,
        scene: SceneId,
        stored: BTreeMap<NodeId, StoredHeld>,
        changed_scenes: &BTreeSet<SceneId>,
        changes: &mut Changes,
    ) -> Result<NodeChange> {
        let entries = &self.entries;
        let Some((placed_in, graph)) = (self.scenes.get_mut(&scene)).and_then(|projected| {
            let placed_in = projected.authored_spec()?;
            Some((placed_in, projected.source.graph_source_mut()?))
        }) else {
            return Err(internal_error!(
                "scene {scene} holds placements, but is no graph"
            ));
        };
        let outcome = graph.set_held(stored, (entries, placed_in), changed_scenes)?;
        Ok(self.note_held_outcome(scene, outcome, changes))
    }

    /// Notes in `changes`, and in what the document derives, what [`GraphSource::set_held`] did
    /// in `scene`. Returns what of the scene changed.
    fn note_held_outcome(
        &mut self,
        scene: SceneId,
        outcome: HeldOutcome,
        changes: &mut Changes,
    ) -> NodeChange {
        for node in outcome.gone {
            self.forget_holder(node, scene);
            changes.note_node(scene, node);
        }
        for &node in &outcome.held {
            self.scene_of.insert(node.into(), scene);
            if outcome.change != NodeChange::Layout {
                changes.note_node(scene, node);
            }
        }
        self.interfaces_read.extend(outcome.read_anew);
        for (node, tables) in outcome.tables {
            self.note_node_tables(node, tables);
        }
        outcome.change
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
    pub(super) fn note_node_tables(&mut self, node: NodeId, slots: BTreeSet<SlotPath>) {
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
        // A UiNode's are forgotten with it (`Self::forget_holder`).
        let scene_of = &self.scene_of;
        self.table_changed_at.retain(|table, _| match table {
            TableAt::Scene(id) => stored.get(id).is_some_and(|scene| scene.table().is_some()),
            TableAt::NodeInput { node, .. } => (scene_of.get(&HolderId::Node(*node)))
                .is_some_and(|scene| stored.contains_key(scene)),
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
                    let removed = match (self.scenes.get_mut(&previous))
                        .and_then(|scene| scene.source.graph_source_mut())
                    {
                        Some(previous_scene) => previous_scene.remove_canvas_node(*node),
                        None => vec![*node],
                    };
                    for removed in removed {
                        self.forget_holder(removed, previous);
                    }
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
                EntrySource::Switcher(switcher) => {
                    let previous = match self.scenes.remove(&id).map(|scene| scene.source) {
                        Some(EntrySource::Switcher(previous)) => Some(previous),
                        _ => None,
                    };
                    let read = SwitcherRead::Whole(switcher);
                    let (projected, _) =
                        self.project_switcher(id, previous, read, &changed_scenes, &mut changes)?;
                    EntrySource::Switcher(projected)
                }
            };
            if renamed
                && source.copy_source().is_none()
                && !matches!(source, EntrySource::AuthoredTable(_))
            {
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
            .filter(|node| !stored.nodes.contains_key(node))
            .collect();
        for node in gone {
            for removed in scene.remove_canvas_node(node) {
                self.forget_holder(removed, id);
                changes.note_node(id, removed);
            }
        }
        for (node_id, raw) in stored.nodes {
            if self.projected.get(&node_id) == Some(&raw) {
                continue;
            }
            changes.note_node(id, node_id);
            let node = store::parse_node(raw.clone())?;
            self.projected.insert(node_id, raw);
            self.scene_of.insert(node_id.into(), id);
            let outcome = scene.set_node(node_id, node, (&self.entries, spec))?;
            self.interfaces_read.insert(node_id);
            self.note_node_outcome(id, outcome, changes);
        }
        // Pins read from the project's scenes: a UiNode the document brought or
        // changed, and a UiNode whose scene, or a scene its role inputs place,
        // changed - an update, a file relinked, a hot reload.
        let shaped: Vec<NodeId> = (scene.graph.nodes())
            .filter(|(_, node)| {
                (self.entries_shaping_pins_of(&node.payload.node).iter())
                    .any(|entry| changed_scenes.contains(entry))
            })
            .map(|(node, _)| node)
            .collect();
        for node in shaped {
            scene.refresh_from_entries(node, &self.entries, spec);
            self.interfaces_read.insert(node);
            let nested =
                (scene.nested.iter()).filter(|(_, at)| at.path.root == HolderId::Node(node));
            self.interfaces_read
                .extend(nested.map(|(nested, _)| *nested));
        }
        let held = scene.set_held(stored.held, (&self.entries, spec), changed_scenes)?;
        self.note_held_outcome(id, held, changes);
        if scene.stored_wires != stored.wires || scene.conversions != stored.conversions {
            changes.note_wires(id);
        }
        scene.stored_wires = stored.wires;
        scene.conversions = stored.conversions;
        scene.project_wires_and_bindings()?;
        Ok(scene)
    }

    /// Forgets the UiNodes of `scene`, gone, if it was a graph; its clips, its layers and the
    /// placements nested in them, if it was a Switcher.
    fn forget_graph(&mut self, id: SceneId, scene: &EntryInProject) {
        if let Some(graph) = scene.graph_source() {
            let held = graph.held.keys().chain(graph.nested.keys()).copied();
            for node in (graph.graph.nodes().map(|(node, _)| node)).chain(held) {
                self.forget_holder(node, id);
            }
        }
        if let Some(switcher) = scene.switcher_source() {
            for node in switcher.ids() {
                self.forget_holder(node, id);
            }
        }
    }

    /// Notes in `changes`, and in what the document derives, what [`GraphSource::set_node`] did
    /// in `scene`.
    fn note_node_outcome(&mut self, scene: SceneId, outcome: NodeOutcome, changes: &mut Changes) {
        for node in outcome.nested {
            self.scene_of.insert(node.into(), scene);
            self.interfaces_read.insert(node);
            changes.note_node(scene, node);
        }
        for node in outcome.nested_gone {
            self.forget_holder(node, scene);
            changes.note_node(scene, node);
        }
        for (node, tables) in outcome.tables {
            self.note_node_tables(node, tables);
        }
    }

    /// Forgets `holder`, gone from `scene`: where it is, and for a UiNode or a placement what the
    /// document derives of it.
    pub(super) fn forget_holder(&mut self, holder: impl Into<HolderId>, scene: SceneId) {
        let holder = holder.into();
        if let HolderId::Node(node) = holder {
            self.table_changed_at.retain(|table, _| {
                !matches!(table, TableAt::NodeInput { node: held_by, .. } if *held_by == node)
            });
            self.interfaces_read.insert(node);
            self.projected.remove(&node);
        }
        if self.scene_of.get(&holder) == Some(&scene) {
            self.scene_of.remove(&holder);
        }
    }
}

/// An authored scene's wires, shown and stored, their conversions, and where the placements
/// nested in its UiNodes are, for a test to compare.
#[cfg(test)]
type SceneWires = (
    SceneId,
    Vec<Wire<NodeId>>,
    BTreeSet<Wire<NodeId>>,
    BTreeMap<egui_noodle::InPin<NodeId>, slots::Conversion>,
    BTreeMap<NodeId, NestedAt>,
);

/// An authored scene's UiNodes as shown, for a test to compare: their position,
/// what they place, their slot values and split pins and the placements nested in them, whether
/// their pins are known.
#[cfg(test)]
type SceneNodes = (
    SceneId,
    Vec<(NodeId, egui::Pos2, super::StoredKind, String, bool)>,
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
                        graph.nested.clone(),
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
                            let payload = &shown.payload;
                            let nested: Vec<_> = (payload.node.nested_placements())
                                .map(|placement| {
                                    let derived = &placement.values.derived;
                                    (
                                        placement.id,
                                        &placement.placed,
                                        &placement.values.values,
                                        &placement.values_set_by_owner,
                                        placement.quality,
                                        derived.binding(),
                                        derived.interface().is_some(),
                                    )
                                })
                                .collect();
                            let outputs: Vec<_> = (payload.node.nested().values())
                                .map(|nested| &nested.chosen_output)
                                .collect();
                            let slot_values_and_split_pins = format!(
                                "{:?} {:?} {:?} {} {:?} {:?} {nested:?} {outputs:?}",
                                payload.node.slot_values(),
                                payload.node.split_pins,
                                payload.derived().binding(),
                                payload.node.enabled,
                                payload.node.filter,
                                payload.node.quality()
                            );
                            let has_interface = payload.derived().interface().is_some();
                            (
                                node,
                                shown.pos,
                                payload.node.kind.to_stored(),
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
        let held = |document: &Document| -> Vec<String> {
            (document.scenes.values())
                .filter_map(|scene| scene.graph_source())
                .flat_map(|graph| &graph.held)
                .map(|(id, held)| {
                    let placements: Vec<_> = (held.placement.placements().into_iter())
                        .map(|placement| {
                            let derived = &placement.values.derived;
                            (
                                placement.id,
                                &placement.placed,
                                &placement.values.values,
                                derived.binding(),
                                derived.interface().is_some(),
                            )
                        })
                        .collect();
                    format!("{id} {:?} {placements:?}", held.held_by)
                })
                .collect()
        };
        assert_eq!(held(self), held(&fresh), "held placements differ");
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
        // Their values too, which the runtime reads and what they compile to leaves out.
        let switchers = |document: &Document| -> Vec<(SceneId, coollab_formats::Switcher, u64)> {
            (document.scenes.iter())
                .filter_map(|(id, scene)| {
                    let source = scene.switcher_source()?;
                    let mut values = std::collections::hash_map::DefaultHasher::new();
                    for holder in source.ids() {
                        holder.hash(&mut values);
                        if let Some(held) = document.input_values(holder) {
                            held.hash_slot_values(&mut values);
                        }
                    }
                    Some((*id, source.compiled(*id), values.finish()))
                })
                .collect()
        };
        assert_eq!(switchers(self), switchers(&fresh), "switchers differ");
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

/// A placement nested in an input as the document stores it, with those nested in it in turn.
pub(super) struct StoredNested {
    input: SlotId,
    id: NodeId,
    chosen_output: Option<OutputId>,
    node: StoredNode,
    of_an_older_format: bool,
    nested: Vec<StoredNested>,
}

/// The placements nested in the inputs of `node`, taken out of it, each with those nested in it.
pub(super) fn take_nested(node: &mut StoredNode) -> Result<Vec<StoredNested>> {
    nested_of(std::mem::take(&mut node.owned))
}

/// The placements `owned` nests in the inputs of their holder, each with those nested in it.
pub(super) fn nested_of(owned: BTreeMap<SlotId, StoredOwned>) -> Result<Vec<StoredNested>> {
    (owned.into_iter())
        .map(|(input, owned)| {
            let StoredOwned {
                id,
                chosen_output,
                mut node,
                of_an_older_format,
            } = owned;
            let chosen_output = (chosen_output.map(|output| output.parse()).transpose())
                .with_internal_context(|| format!("node {id} holds no output id"))?
                .map(OutputId);
            let nested = take_nested(&mut node)?;
            Ok(StoredNested {
                input,
                id,
                chosen_output,
                node,
                of_an_older_format,
                nested,
            })
        })
        .collect()
}

/// What the document authors on `node`, and where it sits.
pub(super) fn authored(mut node: StoredNode) -> Result<(AuthoredUiNode, Pos2)> {
    let split_pins = node.split_pins()?;
    let tables = node.take_tables()?;
    let authored = AuthoredUiNode {
        kind: node.kind,
        slot_values: node.slot_values,
        split_pins,
        tables,
        enabled: node.enabled,
        filter: node.filter,
        quality: node.quality,
        values_set_by_owner: node.values_set_by_owner,
    };
    Ok((authored, node.pos))
}

/// `stored`, nested in the inputs of `holder`, at `path`: each a placement, nothing derived of it
/// yet, its chosen output not resolved ([`resolve_outputs`]). Where each is goes onto `at`.
pub(super) fn nested_tree(
    stored: Vec<StoredNested>,
    holder: HolderId,
    path: &NestedPath,
    at: &mut Vec<(NodeId, NestedAt)>,
) -> Result<BTreeMap<SlotId, NestedPlacement>> {
    let mut tree = BTreeMap::new();
    for nested in stored {
        let StoredNested {
            input,
            id,
            chosen_output,
            node,
            of_an_older_format,
            nested,
        } = nested;
        let mut path = path.clone();
        path.inputs.push(input.clone());
        let mut placement = stored_placement(node, id)?;
        placement.nested = nested_tree(nested, id.into(), &path, at)?;
        let nested_at = NestedAt {
            path,
            holder,
            input: input.clone(),
            chosen_output,
            of_an_older_format,
        };
        at.push((id, nested_at));
        let nested = NestedPlacement {
            chosen_output: chosen_slot(&placement.values.derived, chosen_output),
            placement,
        };
        tree.insert(input, nested);
    }
    Ok(tree)
}

/// The placement `node`, of id `id`, stores, held by a clip or nested in an input: nothing derived
/// of it yet.
pub(super) fn stored_placement(node: StoredNode, id: NodeId) -> Result<Placement> {
    let (authored, _) = authored(node)?;
    match authored.into_ui_node(id, String::new()).kind {
        UiNodeKind::Placement(placement) => Ok(placement),
        _ => Err(internal_error!(
            "node {id}, a clip or nested in an input, places no scene"
        )),
    }
}

/// The output of id `chosen` of a placement whose pins `derived` reads: `None` while its pins are
/// not known, and where they no longer have it - a stale output of an older document, which no
/// longer counts ([`NestedAt::chosen_output`]).
fn chosen_slot(derived: &Derived, chosen: Option<OutputId>) -> Option<SlotId> {
    Some(derived.output_pin(chosen?)?.path.slot.clone())
}

/// The output each placement of `nested` was wired from into its input, at any depth, read again
/// through its pins from where `index` says it is.
pub(super) fn resolve_outputs(
    nested: &mut BTreeMap<SlotId, NestedPlacement>,
    index: &BTreeMap<NodeId, NestedAt>,
) {
    for nested in nested.values_mut() {
        if let Some(at) = index.get(&NodeId::placing(nested.placement.id)) {
            nested.chosen_output = chosen_slot(&nested.placement.values.derived, at.chosen_output);
        }
        resolve_outputs(&mut nested.placement.nested, index);
    }
}

/// What is derived of each placement of `old`, nested in inputs, moved onto the placement of
/// `new` of its id placing the same scene, its label with it; each other placement of `new`
/// derived from `entries`, placed in a scene such as `placed_in`. Returns whether every placement
/// of `new` kept what was derived of it.
pub(super) fn carry_nested_derived(
    old: &mut BTreeMap<SlotId, NestedPlacement>,
    new: &mut BTreeMap<SlotId, NestedPlacement>,
    entries: &DerivedEntries,
    placed_in: AuthoredSceneSpec,
) -> bool {
    let mut held = BTreeMap::new();
    drain_derived(old, &mut held);
    carry_derived(new, &mut held, entries, placed_in)
}

/// The placement `id` the document stores as `raw`, a UiNode's map, with those nested in it, where
/// each is noted onto `at`.
pub(super) fn placement_with_nested(
    raw: serde_json::Value,
    id: NodeId,
    at: &mut Vec<(NodeId, NestedAt)>,
) -> Result<Placement> {
    let mut node = store::parse_node(raw)?;
    let nested = take_nested(&mut node)?;
    let mut placement = stored_placement(node, id)?;
    let path = NestedPath {
        root: id.into(),
        inputs: Vec::new(),
    };
    placement.nested = nested_tree(nested, id.into(), &path, at)?;
    Ok(placement)
}

/// What is derived of `placement`, and of those nested in it, carried over from `previous`
/// ([`carry_placement_derived`]), else read from `entries`, as placed in a scene such as
/// `placed_in`. Returns whether all of it was carried over.
pub(super) fn carry_or_refresh(
    previous: Option<&mut Placement>,
    placement: &mut Placement,
    entries: &DerivedEntries,
    placed_in: AuthoredSceneSpec,
) -> bool {
    match previous {
        Some(previous) => carry_placement_derived(previous, placement, entries, placed_in),
        None => {
            refresh_placement(placement, entries, placed_in);
            false
        }
    }
}

/// The slots whose table differs between `old` and `new`.
pub(super) fn changed_tables(
    old: &BTreeMap<SlotPath, AuthoredTable>,
    new: &BTreeMap<SlotPath, AuthoredTable>,
) -> BTreeSet<SlotPath> {
    (old.keys().chain(new.keys()))
        .filter(|slot| old.get(*slot) != new.get(*slot))
        .cloned()
        .collect()
}

/// [`carry_nested_derived`] for `old` and `new` themselves too, each a placement held by none.
pub(super) fn carry_placement_derived(
    old: &mut Placement,
    new: &mut Placement,
    entries: &DerivedEntries,
    placed_in: AuthoredSceneSpec,
) -> bool {
    let kept = old.placed == new.placed;
    if kept {
        new.values.derived = std::mem::replace(&mut old.values.derived, Derived::pending());
        new.label = std::mem::take(&mut old.label);
    } else {
        refresh_one_placement(new, entries, placed_in);
    }
    carry_nested_derived(&mut old.nested, &mut new.nested, entries, placed_in) && kept
}

/// What is derived of each placement of `nested`, at any depth, onto `held` by its id, with what
/// it places and its label.
fn drain_derived(
    nested: &mut BTreeMap<SlotId, NestedPlacement>,
    held: &mut BTreeMap<ScenePlacementId, (Placing, String, Derived)>,
) {
    for nested in nested.values_mut() {
        let placement = &mut nested.placement;
        let derived = std::mem::replace(&mut placement.values.derived, Derived::pending());
        let label = std::mem::take(&mut placement.label);
        held.insert(placement.id, (placement.placed.clone(), label, derived));
        drain_derived(&mut placement.nested, held);
    }
}

/// See [`carry_nested_derived`].
fn carry_derived(
    nested: &mut BTreeMap<SlotId, NestedPlacement>,
    held: &mut BTreeMap<ScenePlacementId, (Placing, String, Derived)>,
    entries: &DerivedEntries,
    placed_in: AuthoredSceneSpec,
) -> bool {
    let mut all_kept = true;
    for nested in nested.values_mut() {
        let placement = &mut nested.placement;
        match held.remove(&placement.id) {
            Some((placed, label, derived)) if placed == placement.placed => {
                placement.values.derived = derived;
                placement.label = label;
            }
            Some(_) | None => {
                refresh_one_placement(placement, entries, placed_in);
                all_kept = false;
            }
        }
        all_kept &= carry_derived(&mut placement.nested, held, entries, placed_in);
    }
    all_kept
}

/// Every placement of `node` - its own, and those nested in it at any depth - by its id.
pub(super) fn placements_of(node: &UiNode) -> impl Iterator<Item = (NodeId, &Placement)> {
    (node.placement().into_iter().chain(node.nested_placements()))
        .map(|placement| (NodeId::placing(placement.id), placement))
}

/// What of `node` compiles, beside its kind: the placements nested in it, which an intrinsic
/// UiNode's kind does not hold.
fn nested_compile_hash(node: &UiNode) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (input, nested) in node.nested() {
        (input, &nested.chosen_output).hash(&mut hasher);
        nested.placement.hash_compiled(&mut hasher);
    }
    hasher.finish()
}

/// What [`GraphSource::set_node`] did: what of its scene changed, the tables that changed, by the
/// UiNode or nested placement holding them, and the placements nested in it, now and gone.
pub(super) struct NodeOutcome {
    change: NodeChange,
    tables: Vec<(NodeId, BTreeSet<SlotPath>)>,
    nested: Vec<NodeId>,
    nested_gone: Vec<NodeId>,
}

impl GraphSource {
    /// Removes the UiNode `node` of the canvas, and the placements nested in it: their ids.
    fn remove_canvas_node(&mut self, node: NodeId) -> Vec<NodeId> {
        self.graph.remove_node(node);
        let mut removed = vec![node];
        removed.extend(self.take_nested_index(node));
        removed
    }

    /// Forgets where the placements nested in the canvas UiNode `node` are: their ids.
    fn take_nested_index(&mut self, node: NodeId) -> Vec<NodeId> {
        let ids: Vec<NodeId> = (self.nested.iter())
            .filter(|(_, at)| at.path.root == HolderId::Node(node))
            .map(|(id, _)| *id)
            .collect();
        for id in &ids {
            self.nested.remove(id);
        }
        ids
    }

    /// Whether the document stores some placement nested in its UiNodes as a document of format 13
    /// or older did ([`NestedAt::of_an_older_format`]): only the whole graph read again nests it.
    fn holds_an_older_nesting(&self) -> bool {
        self.nested.values().any(|at| at.of_an_older_format)
    }

    /// What it holds off its canvas set to `stored`, what the document stores of it, the
    /// placements nested in each with it: what is derived of each carried over from what it held,
    /// where it places the same scene - but for one placing one of `changed_scenes` -, else read
    /// from `entries`, as placed in a scene such as `placed_in`.
    fn set_held(
        &mut self,
        stored: BTreeMap<NodeId, StoredHeld>,
        (entries, placed_in): (&DerivedEntries, AuthoredSceneSpec),
        changed_scenes: &BTreeSet<SceneId>,
    ) -> Result<HeldOutcome> {
        let (old_compiled, old_values) = held_summary(&self.held);
        let old_held_by: BTreeMap<NodeId, HeldBy<InPin<NodeId>>> = (self.held.iter())
            .map(|(id, held)| (*id, held.held_by))
            .collect();
        let mut old = std::mem::take(&mut self.held);
        let old_at = self.take_nested_in(old.keys().copied().collect());
        let places_a_changed_scene = |placement: &Placement| {
            (placement.placements().iter()).any(|placement| {
                (placement.placed.scene()).is_some_and(|scene| changed_scenes.contains(&scene))
            })
        };
        let mut at = Vec::new();
        let mut read_anew = Vec::new();
        for (id, stored) in stored {
            let mut previous = old.remove(&id);
            // Stored as it was, and placing no scene that changed: nothing to read again.
            if let Some(unchanged) = previous.take_if(|previous| {
                previous.is_stored_as(&stored) && !places_a_changed_scene(&previous.placement)
            }) {
                let nested = old_at.iter().filter(|(_, at)| at.path.root == id.into());
                at.extend(nested.map(|(nested, at)| (*nested, at.clone())));
                self.held.insert(id, unchanged);
                continue;
            }
            let mut placement = placement_with_nested(stored.raw.clone(), id, &mut at)?;
            let previous = (previous.as_mut())
                .filter(|_| !places_a_changed_scene(&placement))
                .map(|previous| &mut previous.placement);
            if !carry_or_refresh(previous, &mut placement, entries, placed_in) {
                read_anew.extend(
                    (placement.placements().iter()).map(|nested| NodeId::placing(nested.id)),
                );
            }
            self.held.insert(id, HeldPlacement::new(placement, stored));
        }
        self.nested.extend(at);
        let GraphSource { held, nested, .. } = self;
        for held in held.values_mut() {
            resolve_outputs(&mut held.placement.nested, nested);
        }
        self.index_held();
        let new_at: BTreeMap<NodeId, NestedAt> = (self.nested.iter())
            .filter(|(_, at)| {
                at.path
                    .root
                    .node()
                    .is_some_and(|root| self.held.contains_key(&root))
            })
            .map(|(id, at)| (*id, at.clone()))
            .collect();
        let new_held_by: BTreeMap<NodeId, HeldBy<InPin<NodeId>>> = (self.held.iter())
            .map(|(id, held)| (*id, held.held_by))
            .collect();
        let (new_compiled, new_values) = held_summary(&self.held);
        let none = PlacementValues::default();
        let tables: Vec<(NodeId, BTreeSet<SlotPath>)> =
            (old_values.keys().chain(new_values.keys()))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .filter_map(|id| {
                    let changed = changed_tables(
                        &old_values.get(id).unwrap_or(&none).tables,
                        &new_values.get(id).unwrap_or(&none).tables,
                    );
                    (!changed.is_empty()).then_some((*id, changed))
                })
                .collect();
        let change = if old_held_by != new_held_by || old_at != new_at || !read_anew.is_empty() {
            NodeChange::Pins
        } else if old_compiled != new_compiled {
            NodeChange::Graph
        } else if old_values != new_values {
            NodeChange::Values
        } else {
            NodeChange::Layout
        };
        let now: BTreeSet<NodeId> = (self.held.keys().copied())
            .chain(new_at.keys().copied())
            .collect();
        let gone = (old_held_by.into_keys().chain(old_at.into_keys()))
            .filter(|gone| !now.contains(gone))
            .collect();
        Ok(HeldOutcome {
            change,
            tables,
            held: now.into_iter().collect(),
            gone,
            read_anew,
        })
    }

    /// Takes out of [`Self::nested`] where each placement nested in one of `roots` is.
    fn take_nested_in(&mut self, roots: BTreeSet<NodeId>) -> BTreeMap<NodeId, NestedAt> {
        let is_under = |at: &NestedAt| {
            at.path
                .root
                .node()
                .is_some_and(|root| roots.contains(&root))
        };
        let taken = (self.nested.iter())
            .filter(|(_, at)| is_under(at))
            .map(|(id, at)| (*id, at.clone()))
            .collect();
        self.nested.retain(|_, at| !is_under(at));
        taken
    }

    /// The canvas UiNode `id` read again from what `entries` now derives
    /// (`ProjectedNode::refresh_from_entries`), the placements nested in it with it.
    pub(super) fn refresh_from_entries(
        &mut self,
        id: NodeId,
        entries: &DerivedEntries,
        placed_in: AuthoredSceneSpec,
    ) {
        if let Some(node) = self.graph.node_mut(id) {
            node.payload.refresh_from_entries(entries, id, placed_in);
            resolve_outputs(node.payload.node.nested_mut(), &self.nested);
        }
    }
}

/// What [`GraphSource::set_held`] did: what of its scene changed, the tables that changed, by the
/// placement holding them, the placements it holds off its canvas and those nested in them, now
/// and gone, and those whose pins were read anew.
pub(super) struct HeldOutcome {
    change: NodeChange,
    tables: Vec<(NodeId, BTreeSet<SlotPath>)>,
    held: Vec<NodeId>,
    gone: Vec<NodeId>,
    read_anew: Vec<NodeId>,
}

/// What [`GraphSource::set_held`] compares of the placements a graph holds off its canvas: what
/// they compile to, and what is set on each of them and on those nested in them, by id.
fn held_summary(
    held: &BTreeMap<NodeId, HeldPlacement>,
) -> (u64, BTreeMap<NodeId, PlacementValues>) {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut values = BTreeMap::new();
    for (id, held) in held {
        (id, held.held_by).hash(&mut hasher);
        held.placement.hash_compiled(&mut hasher);
        for placement in held.placement.placements() {
            values.insert(
                NodeId::placing(placement.id),
                placement.values.values.clone(),
            );
        }
    }
    (hasher.finish(), values)
}

/// What of an authored scene a UiNode, or a Switcher's clip or layer, the projection set changed,
/// from least to most: the most of two changes is their `max`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum NodeChange {
    /// Nothing it means: where it sits, or nothing at all.
    Layout,
    /// Nothing its graph reads: a slot value, a Value's value.
    Values,
    /// What its graph compiles to, or what only its graph's interface reads
    /// (the default set on an Input), none of its pins: derived again.
    Graph,
    /// Its pins, so the wires the scene shows: rewired, then derived again.
    Pins,
}

/// What the pins of a UiNode of `kind` come from. For one placing a scene: that scene, and what
/// it places it as (a pack's pins are a rule's). Else its own interface
/// (`UiNodeKind::own_interface`), `None` for a kind whose pins cannot be drawn.
fn pin_source(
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
    /// Adds the UiNode `id` as the document stores it, the placements nested in it with it, or
    /// changes it to that: what is derived of a placement is read again when what its pins come
    /// from changed. Returns what of its graph that changed: its pins when it is new, places
    /// another scene, declares other pins of its own, splits other inputs or nests other
    /// placements; the graph alone when only what its kind compiles to did
    /// (`UiNodeKind::compile_hash`), or what only its graph's interface reads, an Input's default
    /// among it (`UiNodeKind::interface_only_hash`); else its values, or only where it sits. A
    /// UiNode new or placing something else reads its pins at once, from `entries`, as placed in a
    /// scene such as `placed_in`.
    fn set_node(
        &mut self,
        id: NodeId,
        mut node: StoredNode,
        (entries, placed_in): (&DerivedEntries, AuthoredSceneSpec),
    ) -> Result<NodeOutcome> {
        let stored_nested = take_nested(&mut node)?;
        let (authored, pos) = authored(node)?;
        let mut at = Vec::new();
        let canvas = NestedPath {
            root: id.into(),
            inputs: Vec::new(),
        };
        let tree = nested_tree(stored_nested, id.into(), &canvas, &mut at)?;
        let held_at: BTreeMap<NodeId, NestedAt> = (self.nested.iter())
            .filter(|(_, at)| at.path.root == HolderId::Node(id))
            .map(|(nested, at)| (*nested, at.clone()))
            .collect();
        self.take_nested_index(id);
        let shape_changed = held_at.len() != at.len()
            || (at.iter()).any(|(nested, now)| held_at.get(nested) != Some(now));
        let nested: Vec<NodeId> = at.iter().map(|(nested, _)| *nested).collect();
        self.nested.extend(at);
        let nested_gone: Vec<NodeId> = (held_at.into_keys())
            .filter(|gone| !self.nested.contains_key(gone))
            .collect();
        let Some(existing) = self.graph.node_mut(id) else {
            let mut projected = ProjectedNode::with_nested(entries, authored, tree, id, placed_in);
            resolve_outputs(projected.node.nested_mut(), &self.nested);
            let tables = placements_of(&projected.node)
                .map(|(holder, placement)| {
                    (
                        holder,
                        placement.values.values.tables.keys().cloned().collect(),
                    )
                })
                .collect();
            self.add_node(id, projected, pos)?;
            return Ok(NodeOutcome {
                change: NodeChange::Pins,
                tables,
                nested,
                nested_gone,
            });
        };
        let held = &existing.payload.node;
        // Its label is derived from the entries, read again when its pins are.
        let mut new = authored.into_ui_node(id, held.label(id).into_owned());
        *new.nested_mut() = tree;
        let pins_changed = pin_source(&held.kind) != pin_source(&new.kind);
        let split_changed = held.split_pins != new.split_pins;
        let interface_changed = (held.kind).interface_only_hash(held.slot_value(own_value_input()))
            != (new.kind).interface_only_hash(new.slot_value(own_value_input()));
        let held_placements: BTreeMap<NodeId, &Placement> = placements_of(held).collect();
        let new_placements: BTreeMap<NodeId, &Placement> = placements_of(&new).collect();
        let mut tables = Vec::new();
        let mut values_changed = held.kind.to_stored() != new.kind.to_stored()
            || held.own_values != new.own_values
            || held_placements.len() != new_placements.len();
        // What its compile-time inputs take is compiled: read through the pins it has now, which
        // change only with `Pins`.
        let mut compile_time_changed = false;
        for holder in held_placements.keys().chain(new_placements.keys()) {
            let (held, new) = (held_placements.get(holder), new_placements.get(holder));
            let none = BTreeMap::new();
            let changed = changed_tables(
                held.map_or(&none, |placement| &placement.values.values.tables),
                new.map_or(&none, |placement| &placement.values.values.tables),
            );
            if !changed.is_empty() && !tables.iter().any(|(it, _)| it == holder) {
                tables.push((*holder, changed));
            }
            let (Some(held), Some(new)) = (held, new) else {
                continue;
            };
            values_changed |= held.values.values != new.values.values;
            let derived = &held.values.derived;
            compile_time_changed |= derived.compile_time_values_of(&held.values.values.slot_values)
                != derived.compile_time_values_of(&new.values.values.slot_values);
        }
        if held.placement().is_none() {
            let derived = existing.payload.derived();
            compile_time_changed |= derived.compile_time_values_of(&held.own_values)
                != derived.compile_time_values_of(&new.own_values);
        }
        let held_compiled = (held.kind.compile_hash(), nested_compile_hash(held));
        let others_changed = held.enabled != new.enabled || held.filter != new.filter;
        // What is derived of what kept its pins goes on, until the projection derives it again.
        let held = &mut existing.payload.node;
        if !pins_changed
            && let (Some(held), Some(new)) = (held.kind.placement_mut(), new.kind.placement_mut())
        {
            new.values.derived = std::mem::replace(&mut held.values.derived, Derived::pending());
        }
        let nested_kept =
            carry_nested_derived(held.nested_mut(), new.nested_mut(), entries, placed_in);
        resolve_outputs(new.nested_mut(), &self.nested);
        let compiled_changed =
            held_compiled != (new.kind.compile_hash(), nested_compile_hash(&new));
        let change = match (
            pins_changed || split_changed || shape_changed || !nested_kept,
            compiled_changed || interface_changed || compile_time_changed || others_changed,
        ) {
            (true, _) => NodeChange::Pins,
            (false, true) => NodeChange::Graph,
            // A table it holds is read by its version, as a value is.
            (false, false) if values_changed || !tables.is_empty() => NodeChange::Values,
            (false, false) => NodeChange::Layout,
        };
        existing.payload.node = new;
        if pins_changed {
            existing
                .payload
                .refresh_without_nested(entries, id, placed_in);
            resolve_outputs(existing.payload.node.nested_mut(), &self.nested);
        } else if split_changed {
            let (derived, split_pins) = existing.payload.derived_mut();
            derived.cache_pins(split_pins);
        }
        if existing.pos != pos {
            self.graph.set_pos(id, pos);
        }
        Ok(NodeOutcome {
            change,
            tables,
            nested,
            nested_gone,
        })
    }

    /// [`Self::project_wires`], then each UiNode's placement derived from
    /// what is wired into it, again until both settle: a wire from a member
    /// of a generic output only shows once its UiNode is bound. Then what
    /// each wire takes to plug. What the graph holds off its canvas is bound first, once: nothing
    /// of the user's is wired into it.
    pub(super) fn project_wires_and_bindings(&mut self) -> Result<()> {
        for held in self.held.values_mut() {
            bind_placement(&mut held.placement);
        }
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
    /// unwired picker places (`Derived::picker_defaults`): a lone Outline outlines a Disk, a shape.
    /// A wired input whose producer's type is not known yet stays unbound rather than taking its
    /// picker default: what it reads is the wire's. One that does not place - a generic input wired
    /// nothing, or what it does not take - is left unbound, showing the types it declares: the
    /// compile says why. Returns whether a placement changed. `order` is
    /// [`Self::dependency_order`].
    fn project_bindings(&mut self, order: &[NodeId]) -> bool {
        let mut rebound = false;
        for &id in order {
            // What is nested in it first: what arrives from it binds it.
            if let Some(node) = self.graph.node_mut(id) {
                rebound |= bind_nested(node.payload.node.nested_mut());
            }
            let Some(node) = self.node(id) else {
                continue;
            };
            let (derived, nested) = (node.payload.derived(), node.payload.node.nested());
            let binding = binding_of(derived, |slot| {
                match (self.source_of(id, slot), nested.get(slot)) {
                    (Some(_), _) => self.wired_arriving(id, slot),
                    (None, Some(nested)) => nested_arriving(derived, slot, nested),
                    (None, None) => derived.picker_defaults.get(slot).cloned(),
                }
            });
            if let Some(node) = self.graph.node_mut(id) {
                let (derived, split_pins) = node.payload.derived_mut();
                rebound |= derived.set_binding(binding, split_pins);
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
                let (from, to) = (from.payload.derived(), to.payload.derived());
                (from.interface().is_none() || from.output_pin(wire.from.output).is_some())
                    && (to.interface().is_none() || to.input_pin(wire.to.input).is_some())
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

/// The binding of a placement or UiNode whose pins `derived` reads, what arrives at each of its
/// inputs being `arriving`'s: unbound but for its dimension where it does not place, its pins
/// then showing the types they declare.
fn binding_of(derived: &Derived, arriving: impl Fn(&SlotId) -> Option<Arriving>) -> Binding {
    match derived.interface() {
        Some(interface) => (interface.binding(derived.rule_dimension(), arriving))
            .unwrap_or_else(|_| interface.unbound_binding()),
        None => Binding::default(),
    }
}

/// Binds each placement of `nested`, at any depth, those nested in it first, to what arrives from
/// the placements nested in its inputs, else to what its pickers place
/// (`Derived::picker_defaults`). Returns whether a binding changed.
fn bind_nested(nested: &mut BTreeMap<SlotId, NestedPlacement>) -> bool {
    let mut rebound = false;
    for nested in nested.values_mut() {
        rebound |= bind_placement(&mut nested.placement);
    }
    rebound
}

/// Binds `placement`, nothing wired into it, as [`bind_nested`] binds each placement. Returns
/// whether a binding changed.
pub(super) fn bind_placement(placement: &mut Placement) -> bool {
    let mut rebound = bind_nested(&mut placement.nested);
    let derived = &placement.values.derived;
    let binding = binding_of(derived, |slot| match placement.nested.get(slot) {
        Some(nested) => nested_arriving(derived, slot, nested),
        None => derived.picker_defaults.get(slot).cloned(),
    });
    rebound |= (placement.values.derived).set_binding(binding, &BTreeSet::new());
    rebound
}

/// What arrives from `nested` at the input `input` of the UiNode or placement whose pins `holder`
/// reads: the type and encoding of its output feeding it ([`feeding_output`]); `None` while the
/// pins of either are not known, or where it cannot tell which output feeds it.
fn nested_arriving(holder: &Derived, input: &SlotId, nested: &NestedPlacement) -> Option<Arriving> {
    let derived = &nested.placement.values.derived;
    let holder = holder.interface()?;
    let into = FedInput::Slot {
        slot: holder.input(input.as_str())?,
        holder,
    };
    let output = feeding_output(into, nested).ok()?;
    Some(Arriving {
        slot_type: derived.output_pin(output)?.slot_type.clone(),
        encoding: derived.output_encoding(output),
        conversion: None,
    })
}
