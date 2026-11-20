//! What compilation reads of the document: the graph upstream of a UiNode, in
//! the form `coollab-formats` compiles, and the keys that tell whether it
//! changed.

use super::{Document, NodeId};
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use runtime::operations::UpdateRate;
use slots::Side;
use std::collections::BTreeMap;
use std::hash::Hash;
use utils::{OptionExt, Result, session_hash_with};

impl Document {
    /// What the compiled graph depends on in the UiNodes' *payloads*, which
    /// `Graph` cannot track for us: it hands out `&mut` to a payload it knows
    /// nothing about.
    ///
    /// A hash rather than a revision counter because it must cover *less* than
    /// every UiNode edit: what was authored and which inputs are split, not
    /// the pin values, which are blackboard variables the runtime reads -
    /// changing one must not recompile, which would compile for nothing. Nor
    /// which outputs are split: a member's wire is what compiles.
    pub fn compilation_payload_key(&self) -> u64 {
        session_hash_with(|hasher| {
            for (id, node) in self.nodes() {
                id.hash(hasher);
                node.payload.authored().hash(hasher);
                for split in node.payload.split_pins() {
                    if split.side == Side::Input {
                        split.path.hash(hasher);
                    }
                }
            }
            // What the UiNodes run: each format scene, and the
            // revisions of its files, and each authored table's columns.
            for (id, source_hash) in self.callable_scenes.source_hashes() {
                id.hash(hasher);
                source_hash.hash(hasher);
            }
        })
    }

    /// Changes whenever a wire or a UiNode is added or removed in any scene,
    /// or the conversion chosen on a wire changes: what it compiles to.
    pub fn compiled_graph_key(&self) -> u64 {
        session_hash_with(|hasher| {
            for (id, _, scene) in self.graph_scenes() {
                id.hash(hasher);
                scene.graph.topology_revision().hash(hasher);
                scene.conversions.hash(hasher);
            }
        })
    }

    /// The graph upstream of `root`, in the UI-agnostic form `coollab-formats`
    /// compiles, and its UiNodes: what an error pointing at one by its
    /// `AuthoredId` is looked up among.
    pub fn to_ui_graph(&self, root: NodeId) -> Result<(UiGraph, Vec<NodeId>)> {
        let source = self
            .scene_of(root)
            .and_then(|scene| self.scene(scene)?.graph_source())
            .with_internal_context(|| format!("compiling node {root}, which is in no scene"))?;
        let graph = source.graph();
        // UiNode ids are sparse; `UiGraph` wants dense indices. `ids[index]` is
        // the UiNode at `UiNodeIndex(index)`, whatever order `nodes()` yields.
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
            .map(|(id, node)| UiNode {
                instance_label: node.payload.instance_label().to_owned(),
                authored_id: id.authored_id(),
                scene: node.payload.scene(),
                // TODO(Time) the UiNode's inspector sets it, saved in the
                // document.
                update_rate: UpdateRate::EveryFrame,
                split_inputs: node
                    .payload
                    .split_pins()
                    .iter()
                    .filter(|pin| pin.side == Side::Input)
                    .map(|pin| pin.path.clone())
                    .collect(),
                picks: node.payload.picks().clone(),
            })
            .collect();

        let mut connections = Vec::new();
        for wire in graph.wires() {
            let (Some(from), Some(to)) = (graph.node(wire.from.node), graph.node(wire.to.node))
            else {
                continue;
            };
            // A pin's id is the hash of its path, so the wire finds its pin
            // whatever position the shader now declares it at.
            let (Some(output), Some(input)) = (
                from.payload.output_pin(wire.from.output),
                to.payload.input_pin(wire.to.input),
            ) else {
                continue; // Its pins are not known yet.
            };
            connections.push(UiConnection {
                from: index_of(wire.from.node)?,
                from_output: output.path,
                to: index_of(wire.to.node)?,
                to_input: input.path,
                conversion: source.conversion(wire.to).copied(),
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
