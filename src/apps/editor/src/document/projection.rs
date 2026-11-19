//! How the document's scenes are kept in line with its Loro document: what
//! every commit, import, undo and rollback ends with, from what Loro says it
//! touched. See `242-Projection from Change Events.md`.

use super::callable::refresh_callable_scenes;
use super::events::Touched;
use super::input_id;
use super::store::{StoredGraph, StoredNode};
use super::{
    Changes, Document, GraphNode, GraphSource, NodeId, SceneId, SceneInProject, SceneSource, store,
};
use coollab_formats::ui_graph::reads_rows;
use egui_noodle::{Graph, InPin, InputId, Wire};
use slots::BoundTypes;
use std::collections::{BTreeMap, BTreeSet};
use table::AuthoredTable;
use utils::{Result, internal_error};

impl Document {
    /// Projects what the Loro events since the last projection touched: the
    /// UiNodes and wires of graph scenes one by one, and the document whole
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

    /// The touched UiNodes and wires of graph scenes, the sessions and the
    /// missing files brought in line.
    fn project_nodes_and_wires(&mut self, touched: &Touched) -> Result<Changes> {
        let mut changes = Changes::default();
        self.revision += 1;
        if touched.sessions {
            self.sessions = store::sessions(&self.loro)?;
        }
        if touched.missing {
            self.missing = store::missing(&self.loro)?;
        }
        let mut scenes_to_rewire = BTreeSet::new();
        for (&scene, nodes) in &touched.nodes {
            for &node in nodes {
                self.project_node(scene, node, &mut changes)?;
            }
            scenes_to_rewire.insert(scene);
        }
        for (&scene, inputs) in &touched.wires {
            for &input in inputs {
                let wire = store::wire_read(&self.loro, scene, input)?;
                let graph = self.graph_source_mut(scene)?;
                graph.stored_wires.retain(|stored| stored.to != input);
                graph.stored_wires.extend(wire);
            }
            scenes_to_rewire.insert(scene);
        }
        // TODO(Serialization) rewire only the touched UiNodes and inputs: this
        // walks every wire of the scene at each commit, so a paste of N UiNodes
        // into a scene of W wires is O(N*W) - fine at the sizes measured
        // (`paste_and_undo_of_a_large_graph`), wants an index by UiNode beyond.
        for scene in scenes_to_rewire {
            changes
                .nodes
                .extend(self.graph_source_mut(scene)?.project_wires_and_bindings()?);
        }
        for &scene in &touched.table_rows {
            self.project_table(scene)?;
        }
        Ok(changes)
    }

    /// The UiNode `id` of the graph scene `scene` brought in line: added,
    /// changed, moved from another scene, or removed.
    fn project_node(&mut self, scene: SceneId, id: NodeId, changes: &mut Changes) -> Result<()> {
        let Some(raw) = store::node_read(&self.loro, scene, id)? else {
            if self.scene_of(id) == Some(scene) {
                self.graph_source_mut(scene)?.graph.remove_node(id);
                self.forget_node(id, scene);
                changes.nodes.insert(id);
            }
            return Ok(());
        };
        let previous = self.scene_of(id);
        if previous == Some(scene) && self.projected.get(&id) == Some(&raw) {
            return Ok(());
        }
        if let Some(previous) = previous
            && previous != scene
        {
            self.graph_source_mut(previous)?.graph.remove_node(id);
            self.forget_node(id, previous);
        }
        changes.nodes.insert(id);
        let node = store::parse_node(raw.clone())?;
        self.projected.insert(id, raw);
        self.scene_of.insert(id, scene);
        let callable_scenes = &self.callable_scenes;
        let Some(SceneSource::Graph(graph)) =
            self.scenes.get_mut(&scene).map(|scene| &mut scene.source)
        else {
            return Err(internal_error!("node {id} is in {scene}, not a graph"));
        };
        graph.set_node(id, node)?;
        if let Some(projected) = graph.graph.node_mut(id)
            && projected.payload.interface.is_none()
        {
            projected.payload.refresh_from_scene(callable_scenes, id);
        }
        Ok(())
    }

    /// The authored table `scene` read again, its rows edited: its columns
    /// change only with the scene, read whole again.
    fn project_table(&mut self, scene: SceneId) -> Result<()> {
        let Some(table) = store::table_read(&self.loro, scene)? else {
            return Ok(()); // Gone: the scene's own change projects that.
        };
        self.note_table(scene, &table);
        if let Some(projected) = self.scenes.get_mut(&scene) {
            projected.source = SceneSource::Table(table);
        }
        Ok(())
    }

    /// Notes that the table `scene` changed when `table` is not what it held.
    fn note_table(&mut self, scene: SceneId, table: &AuthoredTable) {
        if self.scenes.get(&scene).and_then(|scene| scene.table()) != Some(table) {
            self.table_changed_at.insert(scene, self.revision);
        }
    }

    fn graph_source_mut(&mut self, scene: SceneId) -> Result<&mut GraphSource> {
        match self.scenes.get_mut(&scene).map(|scene| &mut scene.source) {
            Some(SceneSource::Graph(graph)) => Ok(graph),
            _ => Err(internal_error!(
                "scene {scene} is not a graph the document projected"
            )),
        }
    }

    /// Brings the scenes in line with the Loro document read whole, changing
    /// only what differs so the graphs' revisions only move for a real
    /// change. A scene read from a file whose source or assets changed is
    /// derived again, and the UiNodes placing it read their pins anew.
    pub(super) fn project(&mut self) -> Result<Changes> {
        let mut changes = Changes::default();
        self.revision += 1;
        let stored = store::scenes(&self.loro)?;
        self.assets = store::assets(&self.loro)?;
        self.sessions = store::sessions(&self.loro)?;
        self.missing = store::missing(&self.loro)?;

        let changed_scenes =
            refresh_callable_scenes(&mut self.callable_scenes, &stored, &self.assets);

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
        self.table_changed_at
            .retain(|id, _| stored.get(id).is_some_and(|scene| scene.table().is_some()));
        // A UiNode now in another scene leaves the one it was in first.
        for (scene_id, scene) in &stored {
            let Some(graph) = scene.graph_source() else {
                continue;
            };
            for node in graph.nodes.keys() {
                if let Some(previous) = self.scene_of(*node)
                    && previous != *scene_id
                {
                    if let Some(SceneSource::Graph(previous_scene)) = self
                        .scenes
                        .get_mut(&previous)
                        .map(|scene| &mut scene.source)
                    {
                        previous_scene.graph.remove_node(*node);
                    }
                    self.forget_node(*node, previous);
                }
            }
        }

        for (id, stored_scene) in stored {
            let SceneInProject {
                name,
                tags,
                follows_origin,
                origin,
                source,
            } = stored_scene;
            let renamed = self
                .scenes
                .get(&id)
                .is_some_and(|previous| previous.name != name);
            let source = match source {
                SceneSource::Format(source) => SceneSource::Format(source),
                SceneSource::Table(table) => {
                    self.note_table(id, &table);
                    SceneSource::Table(table)
                }
                SceneSource::Graph(graph) => {
                    let projected = self.project_graph(id, graph, &mut changes, &changed_scenes)?;
                    SceneSource::Graph(projected)
                }
            };
            if renamed && matches!(source, SceneSource::Graph(_)) {
                changes.scenes.insert(id);
            }
            self.scenes.insert(
                id,
                SceneInProject {
                    name,
                    tags,
                    follows_origin,
                    origin,
                    source,
                },
            );
        }
        Ok(changes)
    }

    /// The graph scene `id` brought in line with `stored`: the graph it was,
    /// changed only where it differs.
    fn project_graph(
        &mut self,
        id: SceneId,
        stored: StoredGraph,
        changes: &mut Changes,
        changed_scenes: &BTreeSet<SceneId>,
    ) -> Result<GraphSource> {
        let mut scene = match self.scenes.remove(&id).map(|scene| scene.source) {
            Some(SceneSource::Graph(scene)) => scene,
            _ => {
                changes.scenes.insert(id);
                GraphSource {
                    order: stored.order,
                    graph: Graph::new(),
                    stored_wires: BTreeSet::new(),
                }
            }
        };
        if scene.order != stored.order {
            scene.order = stored.order;
            changes.scenes.insert(id);
        }
        let gone: Vec<NodeId> = scene
            .graph
            .nodes()
            .map(|(node, _)| node)
            .filter(|node| !stored.nodes.contains_key(node))
            .collect();
        for node in gone {
            scene.graph.remove_node(node);
            self.projected.remove(&node);
            self.scene_of.remove(&node);
        }
        for (node_id, raw) in stored.nodes {
            if self.projected.get(&node_id) == Some(&raw) {
                continue;
            }
            changes.nodes.insert(node_id);
            let node = store::parse_node(raw.clone())?;
            self.projected.insert(node_id, raw);
            self.scene_of.insert(node_id, id);
            scene.set_node(node_id, node)?;
        }
        // Pins read from the project's scenes: a UiNode the document brought or
        // changed, and a UiNode whose scene changed - an update, a file
        // relinked.
        let callable_scenes = &self.callable_scenes;
        for (node_id, node) in scene.graph.nodes_mut() {
            let scene_changed = node
                .payload
                .scenes()
                .iter()
                .any(|scene| changed_scenes.contains(scene));
            if node.payload.interface.is_none() || scene_changed {
                node.payload.refresh_from_scene(callable_scenes, node_id);
                changes.nodes.insert(node_id);
            }
        }
        scene.stored_wires = stored.wires;
        changes.nodes.extend(scene.project_wires_and_bindings()?);
        Ok(scene)
    }

    /// Forgets the UiNodes of `scene`, gone, if it was a graph.
    fn forget_graph(&mut self, id: SceneId, scene: &SceneInProject) {
        if let Some(graph) = scene.graph_source() {
            for (node, _) in graph.graph.nodes() {
                self.forget_node(node, id);
            }
        }
    }

    fn forget_node(&mut self, node: NodeId, scene: SceneId) {
        self.projected.remove(&node);
        if self.scene_of.get(&node) == Some(&scene) {
            self.scene_of.remove(&node);
        }
    }
}

/// A graph scene's wires, shown and stored, for a test to compare.
#[cfg(test)]
type SceneWires = (SceneId, Vec<Wire<NodeId>>, BTreeSet<Wire<NodeId>>);

/// A graph scene's UiNodes as shown, for a test to compare: their position,
/// what they place, their pin values and split pins, whether their pins are
/// known.
#[cfg(test)]
type SceneNodes = (
    SceneId,
    Vec<(NodeId, egui::Pos2, super::AuthoredNode, String, bool)>,
);

/// A scene's own fields, for a test to compare: its name, tags, whether it
/// follows its origin, and a graph's order.
#[cfg(test)]
type SceneFields = (SceneId, String, BTreeSet<String>, bool, Option<f64>);

#[cfg(test)]
impl Document {
    /// Fails when the projection differs from the Loro document projected
    /// from scratch: what every commit, import, undo and rollback of every
    /// test checks.
    fn verify_projection(&self) {
        let fresh = Document::from_loro(self.loro.fork(), self.callable_scenes.clone()).unwrap();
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
                    Some((*id, shown, graph.stored_wires.clone()))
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
                        .graph
                        .nodes()
                        .map(|(node, shown)| {
                            let payload = &shown.payload;
                            let pin_values_and_split_pins = format!(
                                "{:?} {:?} {:?} {:?}",
                                payload.pin_values,
                                payload.split_pins,
                                payload.bound_types,
                                payload.inputs_reading_rows
                            );
                            let has_interface = payload.interface.is_some();
                            (
                                node,
                                shown.pos,
                                payload.authored.clone(),
                                pin_values_and_split_pins,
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
                    let order = scene.graph_source().map(|graph| graph.order);
                    (
                        *id,
                        scene.name.clone(),
                        scene.tags.clone(),
                        scene.follows_origin,
                        order,
                    )
                })
                .collect()
        };
        assert_eq!(scenes(self), scenes(&fresh), "scenes differ");
        let tables = |document: &Document| -> Vec<(SceneId, AuthoredTable)> {
            document
                .tables()
                .map(|(id, table)| (id, table.clone()))
                .collect()
        };
        assert_eq!(tables(self), tables(&fresh), "tables differ");
        assert_eq!(self.assets, fresh.assets, "assets differ");
        assert_eq!(self.sessions, fresh.sessions, "sessions differ");
        assert_eq!(self.missing, fresh.missing, "missing files differ");
    }
}

impl GraphSource {
    /// Adds the UiNode `id` as the document stores it, or changes it to that:
    /// its interface is dropped, to be read again, when what it places
    /// changed.
    fn set_node(&mut self, id: NodeId, node: StoredNode) -> Result<()> {
        let split_pins = node.split_pins()?;
        match self.graph.node_mut(id) {
            Some(existing) => {
                if existing.payload.authored != node.authored {
                    existing.payload.authored = node.authored;
                    existing.payload.interface = None;
                }
                existing.payload.split_pins = split_pins;
                existing.payload.pin_values = node.pin_values;
                if existing.pos != node.pos {
                    self.graph.set_pos(id, node.pos);
                }
            }
            None => {
                let payload =
                    GraphNode::without_interface(node.authored, node.pin_values, split_pins);
                self.graph
                    .add_node(id, payload, node.pos)
                    .map_err(|_| internal_error!("node {id} was projected twice"))?;
            }
        }
        Ok(())
    }

    /// [`Self::project_wires`], then each UiNode's generic inputs bound to
    /// the types of what is wired into them, and the inputs reading rows
    /// found, again until both settle: a wire from a member of a generic
    /// output only shows once its UiNode is bound. Returns the UiNodes whose
    /// wires or pins changed.
    fn project_wires_and_bindings(&mut self) -> Result<BTreeSet<NodeId>> {
        let mut touched = self.project_wires()?;
        // Each round settles at least one more UiNode down a chain.
        for _ in 0..=self.graph.nodes().count() {
            let rebound = self.bind_inputs();
            if rebound.is_empty() {
                return Ok(touched);
            }
            touched.extend(rebound);
            touched.extend(self.project_wires()?);
        }
        Err(internal_error!(
            "the bindings of a graph's generic inputs do not settle"
        ))
    }

    /// Binds each UiNode's generic inputs to the types of the outputs wired
    /// into them, and finds the inputs reading rows of the Table or the
    /// column wired into them, producers first, so a chain of UiNodes keeping
    /// "the same Table", or each applied to every row, carries its types
    /// through, as the compile does (`coollab_formats::ui_graph`). One wired
    /// nothing, or what it does not take, leaves its UiNode unbound, showing
    /// the types it declares: the compile says why. Returns the UiNodes
    /// whose bound types or inputs reading rows changed.
    fn bind_inputs(&mut self) -> BTreeSet<NodeId> {
        let mut rebound = BTreeSet::new();
        for id in self.dependency_order() {
            let Some(node) = self.graph.node(id) else {
                continue;
            };
            let bound_types = match node.payload.interface.as_deref() {
                Some(interface) if interface.is_generic() => interface
                    .bind(|input| {
                        let input = input_id(input.as_str());
                        let source = self.graph.sources_of(InPin { node: id, input }).next()?;
                        let producer = &self.graph.node(source.node)?.payload;
                        Some(producer.output_pin(source.output)?.slot_type)
                    })
                    .unwrap_or_default(),
                Some(_) | None => BoundTypes::default(),
            };
            let inputs_reading_rows = self.inputs_reading_rows(id, &bound_types);
            if let Some(node) = self.graph.node_mut(id)
                && (node.payload.bound_types != bound_types
                    || node.payload.inputs_reading_rows != inputs_reading_rows)
            {
                node.payload.bound_types = bound_types;
                node.payload.inputs_reading_rows = inputs_reading_rows;
                rebound.insert(id);
            }
        }
        rebound
    }

    /// The inputs of the UiNode `id`, its generic ones bound to
    /// `bound_types`, reading one row at a time of what is wired into them.
    fn inputs_reading_rows(&self, id: NodeId, bound_types: &BoundTypes) -> BTreeSet<InputId> {
        let Some(node) = self.graph.node(id) else {
            return BTreeSet::new();
        };
        node.payload
            .scene_inputs()
            .filter_map(|slot| {
                let contract = &slot.contract;
                let input = input_id(contract.id.as_str());
                let source = self.graph.sources_of(InPin { node: id, input }).next()?;
                let wired = self
                    .graph
                    .node(source.node)?
                    .payload
                    .output_pin(source.output)?
                    .slot_type;
                let input_type = bound_types
                    .type_of(&contract.id)
                    .cloned()
                    .unwrap_or_else(|| contract.slot_type());
                reads_rows(&wired, &contract.id, &input_type, contract.role.as_ref())
                    .then_some(input)
            })
            .collect()
    }

    /// Every UiNode, each after those wired into it; a cycle is cut where
    /// the walk first meets it.
    fn dependency_order(&self) -> Vec<NodeId> {
        let mut producers: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for wire in self.graph.wires() {
            producers
                .entry(wire.to.node)
                .or_default()
                .push(wire.from.node);
        }
        let mut order = Vec::new();
        let mut visited = BTreeSet::new();
        for (id, _) in self.graph.nodes() {
            push_producers_first(id, &producers, &mut visited, &mut order);
        }
        order
    }

    /// Shows the wires the document holds, less those whose UiNodes are gone
    /// (one deleted by a teammate while another wired it) and those into or
    /// out of a pin the UiNode no longer draws: its scene lost it, or it is a
    /// member of a pin recomposed since. A UiNode whose pins are not known yet
    /// keeps its wires: nothing is known about its pins. Returns the UiNodes at
    /// the ends of the wires that changed.
    fn project_wires(&mut self) -> Result<BTreeSet<NodeId>> {
        let shown: BTreeSet<Wire<NodeId>> = self
            .stored_wires
            .iter()
            .copied()
            .filter(|wire| {
                let (Some(from), Some(to)) = (
                    self.graph.node(wire.from.node),
                    self.graph.node(wire.to.node),
                ) else {
                    return false;
                };
                (from.payload.interface.is_none()
                    || from.payload.output_pin(wire.from.output).is_some())
                    && (to.payload.interface.is_none()
                        || to.payload.input_pin(wire.to.input).is_some())
            })
            .collect();
        let current: BTreeSet<Wire<NodeId>> = self.graph.wires().iter().copied().collect();
        let mut touched = BTreeSet::new();
        for wire in current.difference(&shown) {
            self.graph.disconnect(*wire);
            touched.extend([wire.from.node, wire.to.node]);
        }
        for wire in shown.difference(&current) {
            self.graph
                .connect(*wire)
                .map_err(|_| internal_error!("a wire was projected onto a missing node"))?;
            touched.extend([wire.from.node, wire.to.node]);
        }
        Ok(touched)
    }
}

/// Pushes `id` onto `order` after the UiNodes wired into it, each once.
fn push_producers_first(
    id: NodeId,
    producers: &BTreeMap<NodeId, Vec<NodeId>>,
    visited: &mut BTreeSet<NodeId>,
    order: &mut Vec<NodeId>,
) {
    if !visited.insert(id) {
        return;
    }
    for producer in producers.get(&id).into_iter().flatten() {
        push_producers_first(*producer, producers, visited, order);
    }
    order.push(id);
}
