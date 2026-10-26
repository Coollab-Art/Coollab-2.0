//! How the document's scenes are kept in line with its Loro document: what
//! every edit, undo and merge ends with.

use super::{Changes, Document, GraphNode, NodeId, ProjectCatalog, Scene, SceneId, store};
use egui_noodle::{Graph, Wire};
use std::collections::BTreeSet;
use utils::{Result, internal_error};

impl Document {
    /// Brings the scenes' graphs in line with the Loro document, changing only
    /// what differs so their revisions only move for a real change. A node
    /// whose authored part or copy changed is instantiated again from the
    /// project's copies.
    // TODO(Serialization) read only what changed: every edit projects the
    // whole document, so a command of N edits (an import, a multi-node move)
    // reads it N times. Project the edit's scene alone, or follow Loro's diff
    // events.
    pub(super) fn project(&mut self) -> Result<Changes> {
        let mut changes = Changes::default();
        let (stored, stored_copies) = store::scenes(&self.loro)?;
        let changed_copies: BTreeSet<SceneId> = stored_copies
            .iter()
            .filter(|(id, copy)| self.copies.get(id) != Some(copy))
            .map(|(id, _)| *id)
            .chain(
                self.copies
                    .keys()
                    .filter(|id| !stored_copies.contains_key(id))
                    .copied(),
            )
            .collect();
        self.copies = stored_copies;

        let gone: Vec<SceneId> = self
            .scenes
            .keys()
            .copied()
            .filter(|id| !stored.contains_key(id))
            .collect();
        for id in gone {
            if let Some(scene) = self.scenes.remove(&id) {
                for (node, _) in scene.graph.nodes() {
                    self.forget_node(node, id);
                }
            }
            changes.scenes.insert(id);
        }
        // A node now in another scene leaves the one it was in first.
        for (scene_id, scene) in &stored {
            for node in scene.nodes.keys() {
                if let Some(previous) = self.scene_of(*node)
                    && previous != *scene_id
                {
                    if let Some(previous_scene) = self.scenes.get_mut(&previous) {
                        previous_scene.graph.remove_node(*node);
                    }
                    self.forget_node(*node, previous);
                }
            }
        }

        for (id, stored_scene) in stored {
            let scene = self.scenes.entry(id).or_insert_with(|| {
                changes.scenes.insert(id);
                Scene {
                    name: stored_scene.name.clone(),
                    order: stored_scene.order,
                    graph: Graph::new(),
                    stored_wires: BTreeSet::new(),
                }
            });
            if scene.name != stored_scene.name || scene.order != stored_scene.order {
                scene.name = stored_scene.name;
                scene.order = stored_scene.order;
                changes.scenes.insert(id);
            }
            let gone: Vec<NodeId> = scene
                .graph
                .nodes()
                .map(|(node, _)| node)
                .filter(|node| !stored_scene.nodes.contains_key(node))
                .collect();
            for node in gone {
                scene.graph.remove_node(node);
                self.projected.remove(&node);
                self.scene_of.remove(&node);
            }
            for (node_id, raw) in stored_scene.nodes {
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
            // Instantiated from the project's copies: a node the document
            // brought or changed, and a node whose copy changed - an update
            // from the library.
            let catalog = ProjectCatalog {
                copies: &self.copies,
                definitions: &self.definitions,
            };
            for (id, node) in scene.graph.nodes_mut() {
                let copy_changed = node
                    .payload
                    .scenes()
                    .iter()
                    .any(|scene| changed_copies.contains(scene));
                if node.payload.instance.is_none() || copy_changed {
                    node.payload.reinstantiate(&catalog, id);
                    changes.nodes.insert(id);
                }
            }
            scene.stored_wires = stored_scene.wires;
            changes.nodes.extend(scene.project_wires()?);
        }
        Ok(changes)
    }

    fn forget_node(&mut self, node: NodeId, scene: SceneId) {
        self.projected.remove(&node);
        if self.scene_of.get(&node) == Some(&scene) {
            self.scene_of.remove(&node);
        }
    }
}

impl Scene {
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
