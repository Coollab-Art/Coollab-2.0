//! What compilation reads of the document: an authored scene, in the form
//! `coollab-formats` compiles, and the key that tells whether it changed.

use super::scene::GraphSource;
use super::{Document, NodeId, Owner, ProjectedNode, SceneId, UiNode, UiNodeKind};
use coollab_formats::ui_graph::{self, InputDefault, UiConnection, UiGraph, UiNodeIndex};
use coollab_formats::{DEFAULT_FUNCTION_INPUT, Nested};
use slots::{Side, SlotId};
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
        // A UiNode nested in another is no UiNode of the graph, but a placement nested in its
        // owner's.
        let is_nested = |node: &UiNode| node.owner().and_then(Owner::fed).is_some();
        let canvas = || {
            source
                .nodes()
                .filter(|(_, node)| !is_nested(node.payload.node))
        };
        // UiNode ids are sparse; `UiGraph` wants dense indices. `ids[index]` is
        // the UiNode at `UiNodeIndex(index)`, whatever order `nodes()` yields.
        let ids: Vec<NodeId> = canvas().map(|(id, _)| id).collect();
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

        let ui_nodes = canvas()
            .map(|(id, node)| ui_node(source, id, node.payload))
            .collect();

        let mut connections = Vec::new();
        for wire in source.graph().wires() {
            let (Some(from), Some(to)) = (source.node(wire.from.node), source.node(wire.to.node))
            else {
                continue;
            };
            if is_nested(from.payload.node) || is_nested(to.payload.node) {
                continue;
            }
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

    /// The UiNode `node` of the authored scene `scene` alone in its graph, unwired but for what is
    /// nested in it, at the scene's resolution scale: what it shows is what the scene computes of
    /// it. Owned by none, even one nested in an input: its owner, left out, would place it, so a
    /// UiNode read from it would find it built by nobody.
    pub fn ui_graph_of_node_alone(&self, scene: SceneId, node: NodeId) -> Result<UiGraph> {
        #[cfg(any(test, feature = "test-support"))]
        (self.ui_graphs_built).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let source = (self.scene(scene).and_then(|scene| scene.graph_source()))
            .with_internal_context(|| format!("scene {scene} is no graph"))?;
        let placed = (source.node(node))
            .with_internal_context(|| format!("node {node} is not in the graph of its scene"))?;
        let mut alone = ui_node(source, node, placed.payload);
        alone.owner = None;
        Ok(UiGraph {
            resolution_scale: source.resolution_scale(),
            ..UiGraph::new(scene, vec![alone], Vec::new())
        })
    }
}

/// The UiNode `id` of `source` as `coollab-formats` compiles it: its placement setting only the
/// values of its compile-time inputs, what it owns in its inputs nested in it.
fn ui_node(source: &GraphSource, id: NodeId, node: ProjectedNode<'_>) -> ui_graph::UiNode {
    // TODO(Time) the UiNode's inspector sets its placement's update rate, saved in the document.
    let compile_time_values = node.input_values().compile_time_values();
    let kind = (node.kind()).with_values(|_| compile_time_values.clone());
    let mut nested = nested_in(source, id);
    let mut ui_node = ui_graph::UiNode::of_kind(id, kind);
    ui_node.split_inputs = node
        .split_pins()
        .iter()
        .filter(|pin| pin.side == Side::Input)
        .map(|pin| pin.path.clone())
        .collect();
    ui_node.input_default = match node.kind() {
        UiNodeKind::Input(_) => {
            let function = SlotId::new(DEFAULT_FUNCTION_INPUT)
                .ok()
                .and_then(|input| nested.remove(&input));
            match function {
                Some(function) => Some(InputDefault::Function(function)),
                None => (node.input_values().own_value())
                    .map(|(default, _)| InputDefault::Value(default.into_owned())),
            }
        }
        UiNodeKind::Placement { .. }
        | UiNodeKind::InheritedInput(_)
        | UiNodeKind::Output(_)
        | UiNodeKind::Value(_)
        | UiNodeKind::TableOfParticles(_) => None,
    };
    if let Some(placement) = ui_node.placement_mut() {
        placement.nested = nested;
    }
    ui_node.enabled = node.enabled();
    ui_node.filter = node.filter().clone();
    ui_node.owner = node.owner().and_then(Owner::of_a_ui_node);
    ui_node
}

/// What the UiNodes nested in the UiNode `owner` of `source` place, by the input each feeds,
/// those nested in them nested in turn. One whose pins are not known yet is left out, as a wire
/// from it would be.
fn nested_in(source: &GraphSource, owner: NodeId) -> BTreeMap<SlotId, Nested> {
    let owned = source.owned_by.get(&owner).into_iter().flatten();
    let nested = owned.filter_map(|id| {
        let node = source.node(*id)?.payload;
        let (_, input) = node.node.owner()?.fed()?;
        let wire = source.owned_wires.get(id)?;
        let output = node.output_pin(wire.from.output)?.path.slot;
        let (placement, _) = node.node.kind().placement()?;
        let compile_time_values = node.input_values().compile_time_values();
        let mut placement = placement.with_values(&|_| compile_time_values.clone());
        placement.nested = nested_in(source, *id);
        Some((input.clone(), Nested { output, placement }))
    });
    nested.collect()
}
