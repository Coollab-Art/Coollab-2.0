//! What compilation reads of the document: an authored scene, in the form
//! `coollab-formats` compiles, and the key that tells whether it changed.

use super::{
    Document, InputValues, NestedPlacement, NodeId, Placement, ProjectedNode, SceneId, UiNodeKind,
    output_id,
};
use coollab_formats::{NestedUiPlacement, StoredKind};
use coollab_formats::ui_graph::{self, UiConnection, UiGraph, UiNodeIndex};
use slots::{Side, SlotId};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use utils::{OptionExt, Result, internal_error};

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

    /// What a fresh placement of the scene `scene` shows depends on, as a key: its compile key
    /// ([`Self::compiled_scene_key`]), and the values set inside it and inside the authored
    /// scenes it places, directly or not. Not its tables. Within a session only.
    pub fn scene_version(&self, scene: SceneId) -> Result<u64> {
        let mut hasher = DefaultHasher::new();
        self.compiled_scene_key(scene)?.hash(&mut hasher);
        let mut reached = vec![scene];
        let mut index = 0;
        while let Some(&at) = reached.get(index) {
            index += 1;
            let mut ids: BTreeSet<NodeId> = (self.placements_in(at)).map(|(id, _)| id).collect();
            if let Some(source) = self.scene(at).and_then(|scene| scene.graph_source()) {
                ids.extend(source.nodes().map(|(id, _)| id));
            }
            if let Some(switcher) = self.switcher(at) {
                ids.extend(switcher.ids());
            }
            for id in ids {
                id.hash(&mut hasher);
                if let Some(values) = self.input_values(id) {
                    values.hash_slot_values(&mut hasher);
                }
            }
            for (_, placement) in self.placements_in(at) {
                if let Some(placed) = placement.placed.placed_entry()
                    && !reached.contains(&placed)
                {
                    reached.push(placed);
                }
            }
        }
        Ok(hasher.finish())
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
        // UiNode ids are sparse; `UiGraph` wants dense indices. `ids[index]` is
        // the UiNode at `UiNodeIndex(index)`, whatever order `nodes()` yields.
        let ids: Vec<NodeId> = source.nodes().map(|(id, _)| id).collect();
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

        let ui_nodes = (source.nodes())
            .map(|(id, node)| ui_node(id, &node.payload))
            .collect();

        let mut connections = Vec::new();
        for wire in source.graph().wires() {
            let (Some(from), Some(to)) = (source.node(wire.from.node), source.node(wire.to.node))
            else {
                continue;
            };
            // A pin's id is the hash of its path, so the wire finds its pin
            // whatever position the shader now declares it at.
            let (Some(output), Some(input)) = (
                from.payload.derived().output_pin(wire.from.output),
                to.payload.derived().input_pin(wire.to.input),
            ) else {
                continue; // Its pins are not known yet.
            };
            connections.push(UiConnection {
                from: index_of(wire.from.node)?,
                from_output: output.path.clone(),
                to: index_of(wire.to.node)?,
                to_input: input.path.clone(),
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

    /// The UiNode `node` of the authored scene `scene` alone in its graph, unwired but for what is
    /// nested in it, at the scene's resolution scale: what it shows is what the scene computes of
    /// it. Owned by none, even one nested in an input: its owner, left out, would place it, so a
    /// UiNode read from it would find it built by nobody.
    pub fn ui_graph_of_node_alone(&self, scene: SceneId, node: NodeId) -> Result<UiGraph> {
        #[cfg(any(test, feature = "test-support"))]
        (self.ui_graphs_built).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let source = (self.scene(scene).and_then(|scene| scene.graph_source()))
            .with_internal_context(|| format!("scene {scene} is no graph"))?;
        let alone = match (source.node(node), source.nested_placement_of(node)) {
            (Some(placed), _) => {
                let mut alone = ui_node(node, &placed.payload);
                alone.owner = None;
                alone
            }
            // A placement nested in an input, as a UiNode of its own.
            (None, Some(nested)) => ui_graph::UiNode::placing(compiled_placement(nested)),
            (None, None) => {
                return Err(internal_error!(
                    "node {node} is not in the graph of its scene"
                ));
            }
        };
        Ok(UiGraph {
            resolution_scale: source.resolution_scale(),
            ..UiGraph::new(scene, vec![alone], Vec::new())
        })
    }
}

/// A graph placing the scene `scene`, named `name`, alone, at the defaults of its inputs: what
/// shows a scene that has no Output UiNode of its own to preview - a Switcher - or a scene as a
/// fresh placement shows it - a thumbnail. Its host is `scene` itself, which keys none of the
/// scene's own values, and its UiNode's id is derived from it.
pub fn scene_placed_alone(scene: SceneId, name: &str) -> UiGraph {
    let node = NodeId::new(0, 0).derived(&format!("placing {scene} alone"));
    UiGraph::new(
        scene,
        vec![ui_graph::UiNode::new(
            node,
            name,
            StoredKind::placing_scene(scene),
        )],
        Vec::new(),
    )
}

/// The UiNode `id` as `coollab-formats` compiles it: its placement setting only the values of its
/// compile-time inputs, and the placements nested in its inputs likewise.
fn ui_node(id: NodeId, node: &ProjectedNode) -> ui_graph::UiNode {
    // TODO(Time) the UiNode's inspector sets its placement's update rate, saved in the document.
    let compile_time_values = node.input_values().compile_time_values();
    let kind = (node.node.kind()).with_values(compile_time_values);
    let mut ui_node = ui_graph::UiNode::of_kind(id, kind);
    *ui_node.nested_mut() = compiled_nested(node.node.nested());
    ui_node.split_inputs = node
        .node
        .split_pins()
        .iter()
        .filter(|pin| pin.side == Side::Input)
        .map(|pin| pin.path.clone())
        .collect();
    ui_node.input_default = match node.node.kind() {
        // An Input of an image gives the function nested in it instead.
        UiNodeKind::Input(_) if ui_node.nested().is_empty() => {
            (node.input_values().own_value()).map(|(default, _)| default.into_owned())
        }
        UiNodeKind::Input(_) => None,
        UiNodeKind::Placement(_)
        | UiNodeKind::InheritedInput(_)
        | UiNodeKind::Output(_)
        | UiNodeKind::Value(_)
        | UiNodeKind::TableOfParticles(_) => None,
    };
    ui_node.enabled = node.node.enabled();
    ui_node.filter = node.node.filter().clone();
    ui_node.owner = node.node.owner().cloned();
    ui_node
}

/// What the placements of `nested` place, by the input each feeds, setting only the values of
/// their compile-time inputs, those nested in them nested in turn. One whose pins are not known
/// yet is left out, as a wire from it would be.
pub(super) fn compiled_nested(
    nested: &BTreeMap<SlotId, NestedPlacement>,
) -> BTreeMap<SlotId, NestedUiPlacement> {
    (nested.iter())
        .filter_map(|(input, nested)| {
            let held = &nested.placement;
            let output = output_id(nested.output.as_str());
            held.values.derived.output_pin(output)?;
            let placement = compiled_placement(held);
            let output = nested.output.clone();
            Some((input.clone(), NestedUiPlacement { output, placement }))
        })
        .collect()
}

/// `placement` as `coollab-formats` compiles it: setting only the values of its compile-time
/// inputs, and the placements nested in it likewise.
pub(super) fn compiled_placement(placement: &Placement) -> coollab_formats::Placement {
    let compile_time_values = InputValues::of_placement(placement).compile_time_values();
    let mut compiled = placement.with_values(compile_time_values);
    compiled.nested = compiled_nested(&placement.nested);
    compiled
}
