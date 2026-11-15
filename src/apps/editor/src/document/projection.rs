//! How the document's scenes are kept in line with its Loro document: what
//! every commit, import, undo and rollback ends with, from what Loro says it
//! touched. See `242-Projection from Change Events.md`.

use super::callable::refresh_callable_scenes;
use super::events::Touched;
use super::store::StoredGraph;
use super::{
    Changes, Document, GraphNode, GraphSource, NodeId, SceneId, SceneInProject, SceneSource, store,
};
use egui_noodle::{Graph, Wire};
use std::collections::BTreeSet;
use utils::{Result, internal_error};

impl Document {
    /// Projects what the Loro events since the last projection touched: the
    /// nodes and wires of graph scenes one by one, and the document whole
    /// for what reaches across it - a scene added, removed or changed
    /// itself, an asset (what scenes read from files are derived from), or
    /// what this version doesn't place.
    pub(super) fn project_touched(&mut self) -> Result<Changes> {
        let touched = self.change_events.take();
        if touched.is_empty() {
            return Ok(Changes::default());
        }
        let changes = if touched.unknown || touched.assets || !touched.scenes.is_empty() {
            self.project()?
        } else {
            self.project_nodes_and_wires(&touched)?
        };
        // Not for a big document: projecting it from scratch at every commit
        // would make a test of a large paste quadratic again.
        #[cfg(test)]
        if self.projected.len() <= 64 {
            self.verify_projection();
        }
        Ok(changes)
    }

    /// The touched nodes and wires of graph scenes, the sessions and the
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
        for (scene, nodes) in &touched.nodes {
            let scene: SceneId = scene.parse()?;
            for node in nodes {
                self.project_node(scene, node, &mut changes)?;
            }
            scenes_to_rewire.insert(scene);
        }
        for (scene, keys) in &touched.wires {
            let scene: SceneId = scene.parse()?;
            for key in keys {
                let input = store::wire_key_input(key)?;
                let wire = store::wire_read(&self.loro, scene, key)?;
                let graph = self.graph_source_mut(scene)?;
                graph.stored_wires.retain(|stored| stored.to != input);
                graph.stored_wires.extend(wire);
            }
            scenes_to_rewire.insert(scene);
        }
        for scene in scenes_to_rewire {
            changes
                .nodes
                .extend(self.graph_source_mut(scene)?.project_wires()?);
        }
        Ok(changes)
    }

    /// The node keyed `key` of the graph scene `scene` brought in line: added,
    /// changed, moved from another scene, or removed.
    fn project_node(&mut self, scene: SceneId, key: &str, changes: &mut Changes) -> Result<()> {
        let id: NodeId = key.parse()?;
        let Some(raw) = store::node_read(&self.loro, scene, key)? else {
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
        match graph.graph.node_mut(id) {
            Some(existing) => {
                if existing.payload.authored != node.authored {
                    existing.payload.authored = node.authored;
                    existing.payload.signature = None;
                }
                existing.payload.pin_values = node.pin_values;
                if existing.pos != node.pos {
                    graph.graph.set_pos(id, node.pos);
                }
            }
            None => {
                let payload = GraphNode::without_signature(node.authored, node.pin_values);
                graph
                    .graph
                    .add_node(id, payload, node.pos)
                    .map_err(|_| internal_error!("node {id} was projected twice"))?;
            }
        }
        if let Some(projected) = graph.graph.node_mut(id)
            && projected.payload.signature.is_none()
        {
            projected.payload.refresh_from_scene(callable_scenes, id);
        }
        Ok(())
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
    /// derived again, and the nodes placing it read their pins anew.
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
        // A node now in another scene leaves the one it was in first.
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
                SceneSource::File(source) => SceneSource::File(source),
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
            match scene.graph.node_mut(node_id) {
                Some(existing) => {
                    if existing.payload.authored != node.authored {
                        existing.payload.authored = node.authored;
                        existing.payload.signature = None;
                    }
                    existing.payload.pin_values = node.pin_values;
                    if existing.pos != node.pos {
                        scene.graph.set_pos(node_id, node.pos);
                    }
                }
                None => {
                    let payload = GraphNode::without_signature(node.authored, node.pin_values);
                    scene
                        .graph
                        .add_node(node_id, payload, node.pos)
                        .map_err(|_| internal_error!("node {node_id} was projected twice"))?;
                }
            }
        }
        // Pins read from the project's scenes: a node the document brought or
        // changed, and a node whose scene changed - an update, a file
        // relinked.
        let callable_scenes = &self.callable_scenes;
        for (node_id, node) in scene.graph.nodes_mut() {
            let scene_changed = node
                .payload
                .scenes()
                .iter()
                .any(|scene| changed_scenes.contains(scene));
            if node.payload.signature.is_none() || scene_changed {
                node.payload.refresh_from_scene(callable_scenes, node_id);
                changes.nodes.insert(node_id);
            }
        }
        scene.stored_wires = stored.wires;
        changes.nodes.extend(scene.project_wires()?);
        Ok(scene)
    }

    /// Forgets the nodes of `scene`, gone, if it was a graph.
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
        assert_eq!(
            self.sessions.keys().collect::<Vec<_>>(),
            fresh.sessions.keys().collect::<Vec<_>>(),
            "sessions differ"
        );
        assert_eq!(self.missing, fresh.missing, "missing files differ");
    }
}

impl GraphSource {
    /// Shows the wires the document holds, less those whose nodes are gone
    /// (one deleted by a teammate while another wired it) and those into an
    /// input the node no longer declares. A node whose pins are not known
    /// yet keeps its wires: nothing is known about its inputs. Returns the
    /// nodes at the ends of the wires that changed.
    fn project_wires(&mut self) -> Result<BTreeSet<NodeId>> {
        let shown: BTreeSet<Wire<NodeId>> = self
            .stored_wires
            .iter()
            .copied()
            .filter(|wire| {
                let Some(to) = self.graph.node(wire.to.node) else {
                    return false;
                };
                self.graph.contains(wire.from.node)
                    && (to.payload.signature.is_none()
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
