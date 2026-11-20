pub(in crate::command) mod add_node;
pub(in crate::command) mod add_node_completing_wire;
pub(in crate::command) mod connect;
pub(in crate::command) mod convert_to_input;
pub(in crate::command) mod convert_to_local_value;
pub(in crate::command) mod copy;
pub(in crate::command) mod cut;
pub(in crate::command) mod delete;
pub(in crate::command) mod duplicate;
pub(in crate::command) mod insert_node_into_wire;
pub(in crate::command) mod move_nodes;
pub(in crate::command) mod move_nodes_by;
pub(in crate::command) mod paste;
pub(in crate::command) mod pick_scene;
pub(in crate::command) mod portable_nodes;
pub(in crate::command) mod recompose_pin;
pub(in crate::command) mod reset_wire_conversion;
pub(in crate::command) mod set_editing_spec;
pub(in crate::command) mod set_label;
pub(in crate::command) mod set_pin_value;
pub(in crate::command) mod set_value;
pub(in crate::command) mod set_wire_conversion;
pub(in crate::command) mod splice_node_into_wire;
pub(in crate::command) mod split_pin;

pub use add_node::AddNode;
pub use add_node_completing_wire::AddNodeCompletingWire;
pub use connect::Connect;
pub use convert_to_input::ConvertToInput;
pub use convert_to_local_value::ConvertToLocalValue;
pub use copy::Copy;
pub use cut::Cut;
pub use delete::Delete;
pub use duplicate::Duplicate;
pub use insert_node_into_wire::InsertNodeIntoWire;
pub use move_nodes::MoveNodes;
pub use move_nodes_by::MoveNodesBy;
pub use paste::Paste;
pub use pick_scene::{PickScene, scenes_fitting};
pub use portable_nodes::PortableNodes;
pub use recompose_pin::RecomposePin;
pub use reset_wire_conversion::ResetWireConversion;
pub use set_editing_spec::SetEditingSpec;
pub use set_label::SetLabel;
pub use set_pin_value::SetPinValue;
pub use set_value::SetValue;
pub use set_wire_conversion::SetWireConversion;
pub use splice_node_into_wire::SpliceNodeIntoWire;
pub use split_pin::SplitPin;

use super::require_nodes;
use crate::command::{Availability, CommandContext};
use crate::document::{Document, Edit, NodeId, UiNodeKind};
use egui_noodle::Wire;
use slots::{Side, SlotPath, SlotType};
use std::collections::BTreeSet;
use utils::OptionExt;

/// The edits that put `wire` in place. Every input holds one wire, so an
/// input already wired is rewired in place - that is the command's job, not
/// the graph's (`egui-noodle` allows several) nor `AddWire`'s (which
/// refuses) - and the conversion chosen for its old source goes. Empty when
/// the wire is already there.
fn connect_edits(document: &Document, wire: Wire<NodeId>) -> Vec<Edit> {
    let Some(graph) = document.graph_of(wire.to.node) else {
        // `AddWire` reports the missing UiNode.
        return vec![Edit::AddWire(wire)];
    };
    if graph.wires().contains(&wire) {
        return Vec::new();
    }
    // A wire the graph hides counts too: the document holds it.
    if !document.holds_wire_into(wire.to) {
        return vec![Edit::AddWire(wire)];
    }
    let mut edits = vec![Edit::Rewire(wire)];
    if document.wire_conversion(wire.to).is_some() {
        edits.push(Edit::SetWireConversion {
            to: wire.to,
            conversion: None,
        });
    }
    edits
}

/// `wire`, or else the one wire selected, alone: what a command acting on a
/// wire acts on when it is not named.
fn wire_or_selected(ctx: &CommandContext, wire: Option<Wire<NodeId>>) -> Option<Wire<NodeId>> {
    wire.or_else(|| {
        let selection = ctx.node_graph.canvas.selection();
        match (selection.nodes.is_empty(), selection.wires.len()) {
            (true, 1) => selection.wires.first().copied(),
            _ => None,
        }
    })
}

/// The wire a command acting on `wire`, or else the one selected, acts on;
/// why it cannot run when there is none or it is gone.
fn available_wire(
    ctx: &CommandContext,
    wire: Option<Wire<NodeId>>,
) -> Result<Wire<NodeId>, Availability> {
    let Some(wire) = wire_or_selected(ctx, wire) else {
        return Err(Availability::Unavailable {
            reason: "no wire is selected - click a wire, or pass `wire`".to_owned(),
        });
    };
    match require_wire(ctx, wire) {
        Availability::Available => Ok(wire),
        unavailable @ Availability::Unavailable { .. } => Err(unavailable),
    }
}

/// The edits that remove the UiNodes `nodes` - each with every wire touching
/// it - plus `wires`, then close the chains they sat in with `bridges`.
fn delete_edits(
    document: &Document,
    nodes: &[NodeId],
    wires: &[Wire<NodeId>],
    bridges: &[Wire<NodeId>],
) -> Vec<Edit> {
    let mut edits: Vec<Edit> = wires
        .iter()
        .filter(|wire| {
            !nodes.contains(&wire.from.node)
                && !nodes.contains(&wire.to.node)
                && document
                    .graph_of(wire.to.node)
                    .is_some_and(|graph| graph.wires().contains(wire))
        })
        .map(|wire| Edit::RemoveWire(*wire))
        .collect();
    edits.extend(
        nodes
            .iter()
            .filter(|node| document.contains(**node))
            .map(|node| Edit::RemoveNode(*node)),
    );
    // A bridge lands on the input the removed UiNode used to feed, which the
    // wires above just freed.
    edits.extend(bridges.iter().map(|bridge| Edit::AddWire(*bridge)));
    edits
}

/// Available while any of the UiNodes `nodes` is still in the document:
/// copying, cutting or duplicating what is left is still what was meant.
fn require_some_nodes(ctx: &CommandContext, nodes: &BTreeSet<NodeId>) -> Availability {
    if nodes.iter().any(|node| ctx.document.contains(*node)) {
        Availability::Available
    } else {
        Availability::Unavailable {
            reason: "no node is selected - select one first".to_owned(),
        }
    }
}

/// Available while the UiNode `node` draws a Bundle pin at `pin` on `side`:
/// what splits or recomposes.
fn require_bundle_pin(
    ctx: &CommandContext,
    node: NodeId,
    side: Side,
    pin: &SlotPath,
) -> Availability {
    let Some(placed) = ctx.document.node(node) else {
        return require_nodes(ctx, [&node]);
    };
    match placed.payload.pin_type_at(side, pin) {
        None => Availability::Unavailable {
            reason: format!(
                "node {node} draws no {side} pin \"{pin}\" - split the Bundle holding it first"
            ),
        },
        Some(slot_type) if !matches!(slot_type, SlotType::Bundle { .. }) => {
            Availability::Unavailable {
                reason: format!(
                    "pin \"{pin}\" is a {slot_type}, not a Bundle: only a Bundle has members"
                ),
            }
        }
        Some(_) => Availability::Available,
    }
}

/// Available only while the wire is still there.
fn require_wire(ctx: &CommandContext, wire: Wire<NodeId>) -> Availability {
    if ctx
        .document
        .graph_of(wire.to.node)
        .is_some_and(|graph| graph.wires().contains(&wire))
    {
        Availability::Available
    } else {
        Availability::Unavailable {
            reason: "that wire is no longer in the graph".to_owned(),
        }
    }
}

/// `node`, or else the one UiNode selected, alone: what a command acting on
/// a UiNode acts on when it is not named.
pub(in crate::command) fn node_or_selected(
    ctx: &CommandContext,
    node: Option<NodeId>,
) -> Option<NodeId> {
    node.or_else(|| {
        let selection = ctx.node_graph.canvas.selection();
        match (selection.nodes.len(), selection.wires.is_empty()) {
            (1, true) => selection.nodes.first().copied(),
            _ => None,
        }
    })
}

/// The UiNode a command acting on `node`, or else the one selected, acts
/// on, and what it is; why it cannot run when there is none or it is gone.
pub(in crate::command) fn available_node<'a>(
    ctx: &'a CommandContext,
    node: Option<NodeId>,
) -> Result<(NodeId, &'a UiNodeKind), Availability> {
    let Some(id) = node_or_selected(ctx, node) else {
        return Err(Availability::Unavailable {
            reason: "no node is selected - click a node, or pass `node`".to_owned(),
        });
    };
    match ctx.document.node(id) {
        Some(node) => Ok((id, node.payload.kind())),
        None => Err(require_nodes(ctx, [&id])),
    }
}

/// Replaces the UiNode `node`, or else the one selected, by the other kind
/// of what it is (`UiNodeKind::converted`): a Value by an Input of its
/// scene, minted an id no other of its scene has, or an Input by a Value.
fn convert_node(ctx: &mut CommandContext, node: Option<NodeId>) -> utils::Result<()> {
    let id = node_or_selected(ctx, node)
        .internal_context("converting no node, which availability refuses")?;
    let scene = ctx
        .document
        .scene_of(id)
        .with_internal_context(|| format!("converting node {id}, which is in no scene"))?;
    let taken = ctx.document.slot_ids_in(scene);
    let kind = ctx
        .document
        .node(id)
        .and_then(|node| node.payload.kind().converted(&taken))
        .with_internal_context(|| format!("converting node {id}, which converts to nothing"))?;
    ctx.apply(Edit::SetKind { id, kind })
}
