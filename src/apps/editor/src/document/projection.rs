//! How the document's scenes are kept in line with its Loro document: what
//! every edit, undo and merge ends with.

use super::catalog::{definition_key, scene_definition};
use super::store::{StoredContent, StoredGraph};
use super::{
    Changes, Document, GraphNode, GraphScene, NodeId, ProjectCatalog, Scene, SceneContent, SceneId,
    store,
};
use egui_noodle::{Graph, Wire};
use std::collections::BTreeSet;
use utils::{Result, internal_error};

impl Document {
    /// Brings the scenes in line with the Loro document, changing only what
    /// differs so the graphs' revisions only move for a real change. A leaf
    /// whose content or assets changed is derived again, and the nodes
    /// running it instantiated anew.
    // TODO(Serialization) read only what changed: every edit projects the
    // whole document, so a command of N edits (an import, a multi-node move)
    // reads it N times, and every import of another session's changes reads
    // the sessions, the missing files and the claims again too, whatever it
    // touched. Project the edit's scene alone, or follow Loro's diff events.
    pub(super) fn project(&mut self) -> Result<Changes> {
        let mut changes = Changes::default();
        self.revision += 1;
        let stored = store::scenes(&self.loro)?;
        self.assets = store::assets(&self.loro)?;
        self.sessions = store::sessions(&self.loro)?;
        self.missing = store::missing(&self.loro)?;
        self.claims = store::claims(&self.loro)?;

        // The leaves whose definition changed, gone ones included: the nodes
        // running them are instantiated anew.
        let mut changed_leaves: BTreeSet<SceneId> = self
            .definitions
            .keys()
            .filter(|id| stored.get(id).and_then(|scene| scene.leaf()).is_none())
            .copied()
            .collect();
        self.definitions
            .retain(|id, _| !changed_leaves.contains(id));
        for (id, scene) in &stored {
            let Some(leaf) = scene.leaf() else {
                continue;
            };
            let key = definition_key(&scene.name, leaf, &self.assets);
            if self
                .definitions
                .get(id)
                .is_none_or(|derived| derived.key != key)
            {
                self.definitions
                    .insert(*id, scene_definition(&scene.name, leaf, &self.assets));
                changed_leaves.insert(*id);
            }
        }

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
            let StoredContent::Graph(graph) = &scene.content else {
                continue;
            };
            for node in graph.nodes.keys() {
                if let Some(previous) = self.scene_of(*node)
                    && previous != *scene_id
                {
                    if let Some(SceneContent::Graph(previous_scene)) = self
                        .scenes
                        .get_mut(&previous)
                        .map(|scene| &mut scene.content)
                    {
                        previous_scene.graph.remove_node(*node);
                    }
                    self.forget_node(*node, previous);
                }
            }
        }

        for (id, stored_scene) in stored {
            let store::StoredScene {
                name,
                tags,
                follows_origin,
                origin,
                content,
            } = stored_scene;
            let renamed = self
                .scenes
                .get(&id)
                .is_some_and(|previous| previous.name != name);
            let content = match content {
                StoredContent::Leaf(leaf) => SceneContent::Leaf(leaf),
                StoredContent::Graph(graph) => {
                    let projected = self.project_graph(id, graph, &mut changes, &changed_leaves)?;
                    SceneContent::Graph(projected)
                }
            };
            if renamed && matches!(content, SceneContent::Graph(_)) {
                changes.scenes.insert(id);
            }
            self.scenes.insert(
                id,
                Scene {
                    name,
                    tags,
                    follows_origin,
                    origin,
                    content,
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
        changed_leaves: &BTreeSet<SceneId>,
    ) -> Result<GraphScene> {
        let mut scene = match self.scenes.remove(&id).map(|scene| scene.content) {
            Some(SceneContent::Graph(scene)) => scene,
            _ => {
                changes.scenes.insert(id);
                GraphScene {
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
                        existing.payload.instance = None;
                    }
                    existing.payload.pin_values = node.pin_values;
                    if existing.pos != node.pos {
                        scene.graph.set_pos(node_id, node.pos);
                    }
                }
                None => {
                    let payload = GraphNode::uninstantiated(node.authored, node.pin_values);
                    scene
                        .graph
                        .add_node(node_id, payload, node.pos)
                        .map_err(|_| internal_error!("node {node_id} was projected twice"))?;
                }
            }
        }
        // Instantiated from the project's leaves: a node the document brought
        // or changed, and a node whose leaf changed - an update, a file
        // relinked.
        let catalog = ProjectCatalog {
            definitions: &self.definitions,
        };
        for (node_id, node) in scene.graph.nodes_mut() {
            let leaf_changed = node
                .payload
                .scenes()
                .iter()
                .any(|scene| changed_leaves.contains(scene));
            if node.payload.instance.is_none() || leaf_changed {
                node.payload.reinstantiate(&catalog, node_id);
                changes.nodes.insert(node_id);
            }
        }
        scene.stored_wires = stored.wires;
        changes.nodes.extend(scene.project_wires()?);
        Ok(scene)
    }

    /// Forgets the nodes of `scene`, gone, if it was a graph.
    fn forget_graph(&mut self, id: SceneId, scene: &Scene) {
        if let Some(graph) = scene.graph_scene() {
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

impl GraphScene {
    /// Shows the wires the document holds, less those whose nodes are gone
    /// (one deleted by a teammate while another wired it) and those into an
    /// input the node no longer declares. A node not instantiated yet keeps
    /// its wires: nothing is known about its inputs. Returns the nodes at the
    /// ends of the wires that changed.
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
                    && (to.payload.instance.is_none()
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
