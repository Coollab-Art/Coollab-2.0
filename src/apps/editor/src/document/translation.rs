//! What compilation reads of the document: an authored scene, in the form
//! `coollab-formats` compiles, and the key that tells whether it changed.

use super::{Document, AuthoredId, SceneId, UiNode, UiNodeKind};
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{self, UiConnection, UiGraph, UiNodeIndex};
use egui_noodle::Node;
use slots::Side;
use std::collections::BTreeMap;
use utils::{OptionExt, Result};

impl Document {
    /// What compiling the authored scene `scene` reads, as a key: its
    /// `Scene`'s compile hash, which the projection keeps current -
    /// its name, its UiGraph (the values of compile-time inputs and whether
    /// each UiNode is enabled among it) and the compile hash of each scene it
    /// runs. Not any other slot value, a Value's value, an editing spec or a
    /// UiNode's position, which the runtime or only the UI reads, or nothing
    /// does: changing one recompiles nothing. Within a session only.
    pub fn compiled_scene_key(&self, scene: SceneId) -> Result<u64> {
        Ok(self.entries.scenes.get(scene)?.compile_hash())
    }

    /// The authored scene `scene`, in the UI-agnostic form `coollab-formats`
    /// compiles.
    pub fn to_ui_graph(&self, scene: SceneId) -> Result<UiGraph> {
        #[cfg(any(test, feature = "test-support"))]
        (self.ui_graphs_built).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let entry = (self.scene(scene))
            .with_internal_context(|| format!("compiling scene {scene}, which is gone"))?;
        let source = (entry.graph_source())
            .with_internal_context(|| format!("compiling scene {scene}, which is no graph"))?;
        let graph = source.graph();
        // UiNode ids are sparse; `UiGraph` wants dense indices. `ids[index]` is
        // the UiNode at `UiNodeIndex(index)`, whatever order `nodes()` yields.
        let ids: Vec<AuthoredId> = graph.nodes().map(|(id, _)| id).collect();
        let indices: BTreeMap<AuthoredId, UiNodeIndex> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, UiNodeIndex(index)))
            .collect();
        let index_of = |id: AuthoredId| {
            indices
                .get(&id)
                .copied()
                .internal_context("a wire refers to a node that is not in the graph")
        };

        let ui_nodes = graph.nodes().map(|(id, node)| ui_node(id, node)).collect();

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
                conversion: source.conversion(wire.to).cloned(),
            });
        }

        Ok(UiGraph {
            scene,
            nodes: ui_nodes,
            connections,
            resolution_scale: source.resolution_scale(),
            owned_entry_copies: entry.dependencies().owned_entry_copies.clone(),
        })
    }

    /// The UiNode `node` of the authored scene `scene` alone in its graph, unwired, at the
    /// scene's resolution scale: what it shows is what the scene computes of it. Owned by none,
    /// even the function placed into an input: its owner, left out, would place it, so a UiNode
    /// read from it would find it built by nobody.
    pub fn ui_graph_of_node_alone(&self, scene: SceneId, node: AuthoredId) -> Result<UiGraph> {
        #[cfg(any(test, feature = "test-support"))]
        (self.ui_graphs_built).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let source = (self.scene(scene).and_then(|scene| scene.graph_source()))
            .with_internal_context(|| format!("scene {scene} is no graph"))?;
        let placed = (source.graph().node(node))
            .with_internal_context(|| format!("node {node} is not in the graph of its scene"))?;
        let alone = ui_graph::UiNode {
            owner: None,
            ..ui_node(node, placed)
        };
        Ok(UiGraph {
            resolution_scale: source.resolution_scale(),
            ..UiGraph::new(scene, vec![alone], Vec::new())
        })
    }
}

/// The UiNode `id` as `coollab-formats` compiles it.
fn ui_node(id: AuthoredId, node: &Node<UiNode>) -> ui_graph::UiNode {
    ui_graph::UiNode {
        instance_label: node.payload.instance_label().to_owned(),
        id,
        kind: node.payload.kind().clone(),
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
        input_default: match node.payload.kind() {
            UiNodeKind::Input(_) => node
                .payload
                .own_value()
                .map(|(default, _)| default.into_owned()),
            UiNodeKind::Scene(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Output(_)
            | UiNodeKind::Value(_)
            | UiNodeKind::Rule(_)
            | UiNodeKind::TableOfParticles(_)
            | UiNodeKind::Expression(_)
            | UiNodeKind::AudioLevels(_) => None,
        },
        enabled: node.payload.enabled(),
        compile_time_values: node.payload.compile_time_values(),
        filter: node.payload.filter().clone(),
        owner: node.payload.owner().cloned(),
        values_set_by_owner: node.payload.values_set_by_owner().clone(),
        quality: node.payload.quality(),
    }
}
