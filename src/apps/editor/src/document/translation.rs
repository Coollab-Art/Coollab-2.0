//! What compilation reads of the document: the graph upstream of a node, in
//! the form `compiler-frontend` compiles, and the keys that tell whether it
//! changed.

use super::{Document, NodeId, SceneId};
use compiler_frontend::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use utils::{OptionExt, Result};

impl Document {
    /// What the compiled graph depends on in the nodes' *payloads*, which
    /// `Graph` cannot track for us: it hands out `&mut` to a payload it knows
    /// nothing about.
    ///
    /// A hash rather than a revision counter because it must cover *less* than
    /// every node edit: what was authored, not the pin values, which are
    /// blackboard variables the runtime reads - changing one must not
    /// recompile, or switching a switcher's scene would build a fresh
    /// `OpSwitcher` and discard the crossfade it had just started.
    pub fn compilation_payload_key(&self) -> u64 {
        // A within-session comparison, never stored, so a hasher that is not
        // stable across Rust versions is fine here - unlike `VariableId`'s.
        let mut hasher = std::hash::DefaultHasher::new();
        for (id, node) in self.nodes() {
            id.hash(&mut hasher);
            node.payload.authored().hash(&mut hasher);
        }
        // What the nodes run.
        for (id, copy) in &self.copies {
            id.hash(&mut hasher);
            copy.origin.content_hash.hash(&mut hasher);
        }
        // An image's path and its file's revision.
        for (id, definition) in &self.image_definitions {
            id.hash(&mut hasher);
            definition.content_hash().hash(&mut hasher);
        }
        hasher.finish()
    }

    /// Changes whenever a wire or a node is added or removed in any scene.
    pub fn topology_key(&self) -> u64 {
        let mut hasher = std::hash::DefaultHasher::new();
        for (id, scene) in &self.scenes {
            id.hash(&mut hasher);
            scene.graph.topology_revision().hash(&mut hasher);
        }
        hasher.finish()
    }

    /// The graph upstream of `root`, in the UI-agnostic form `compiler-frontend`
    /// compiles.
    /// Also the node each `UiNodeIndex` stands for, so an error the build
    /// attaches to an index (`AtNode`) finds its node again.
    pub fn to_ui_graph(&self, root: NodeId) -> Result<(UiGraph<SceneId>, Vec<NodeId>)> {
        let graph = self
            .graph_of(root)
            .with_internal_context(|| format!("compiling node {root}, which is in no scene"))?;
        // Node ids are sparse; `UiGraph` wants dense indices. `ids[index]` is
        // the node at `UiNodeIndex(index)`, whatever order `nodes()` yields.
        let ids: Vec<NodeId> = graph.nodes().map(|(id, _)| id).collect();
        let indices: BTreeMap<NodeId, UiNodeIndex> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, UiNodeIndex(index)))
            .collect();
        let index_of = |id: NodeId| {
            indices
                .get(&id)
                .copied()
                .internal_context("a wire refers to a node that is not in the graph")
        };

        let ui_nodes = graph
            .nodes()
            .map(|(_, node)| UiNode {
                instance_label: node.payload.instance_label().to_owned(),
                config: node.payload.config(),
            })
            .collect();

        let mut connections = Vec::new();
        for wire in graph.wires() {
            let Some(node) = graph.node(wire.to.node) else {
                continue;
            };
            // A pin's id is the hash of its name, so the wire finds its input
            // whatever position the shader now declares it at.
            let Some(pin) = node.payload.input_pin(wire.to.input) else {
                continue; // Not instantiated: no input is known yet.
            };
            connections.push(UiConnection {
                from: index_of(wire.from.node)?,
                to: index_of(wire.to.node)?,
                to_input: pin.name().to_owned(),
            });
        }

        Ok((
            UiGraph {
                nodes: ui_nodes,
                connections,
                root: index_of(root)?,
            },
            ids,
        ))
    }
}
