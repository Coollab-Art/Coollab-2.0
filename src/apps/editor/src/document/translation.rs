//! What compilation reads of the document: an authored scene, in the form
//! `coollab-formats` compiles, and the key that tells whether it changed.

use super::{
    Document, HeldAt, HolderId, InputValues, NestedPlacement, NodeId, Placement, ProjectedNode,
    SceneId, UiNodeKind,
};
use coollab_formats::NestedUiPlacement;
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
            let mut ids: BTreeSet<HolderId> =
                (self.placements_in(at)).map(|(id, _)| id.into()).collect();
            if let Some(source) = self.scene(at).and_then(|scene| scene.graph_source()) {
                ids.extend(source.nodes().map(|(id, _)| HolderId::Node(id)));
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
        (self.scenes_translated).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
                bridge: (source.bridge_steps(wire.to).into_iter())
                    .filter_map(|(_, step)| match step.at {
                        HeldAt::BridgeStep { hop, .. } => {
                            Some((hop, compiled_placement(&step.placement)))
                        }
                        HeldAt::Renderer => None,
                    })
                    .collect(),
            });
        }
        let renderer = (source.held.values())
            .find(|held| held.at == HeldAt::Renderer)
            .map(|held| compiled_placement(&held.placement));

        Ok(UiGraph {
            scene,
            nodes: ui_nodes,
            connections,
            renderer,
            resolution_scale: source.resolution_scale(),
            owned_entry_copies: entry.dependencies().owned_entry_copies.clone(),
        })
    }

    /// The UiNode `node` of the authored scene `scene` alone in its graph, unwired but for what is
    /// nested in it, at the scene's resolution scale: what it shows is what the scene computes of
    /// it. A placement nested in an input, or held off the canvas, is a UiNode of its own there.
    pub fn ui_graph_of_node_alone(&self, scene: SceneId, node: NodeId) -> Result<UiGraph> {
        #[cfg(any(test, feature = "test-support"))]
        (self.scenes_translated).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let source = (self.scene(scene).and_then(|scene| scene.graph_source()))
            .with_internal_context(|| format!("scene {scene} is no graph"))?;
        let alone = match (source.node(node), source.placement_off_canvas(node)) {
            (Some(placed), _) => ui_node(node, &placed.payload),
            (None, Some(placement)) => ui_graph::UiNode::placing(compiled_placement(placement)),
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
    ui_node
}

/// What the placements of `nested` place, by the input each feeds, setting only the values of
/// their compile-time inputs, those nested in them nested in turn. One whose pins are not known
/// yet is left out, as a wire from it would be; one whose scene lacks the output it feeds from is
/// kept, its stand-in output (`projection::output_slot`) failing the compile rather than its input
/// silently left unfed.
pub(super) fn compiled_nested(
    nested: &BTreeMap<SlotId, NestedPlacement>,
) -> BTreeMap<SlotId, NestedUiPlacement> {
    (nested.iter())
        .filter_map(|(input, nested)| {
            let held = &nested.placement;
            held.values.derived.interface()?;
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
