pub(in crate::command) mod add_node;
pub(in crate::command) mod add_node_completing_wire;
pub(in crate::command) mod connect;
pub(in crate::command) mod delete;
pub(in crate::command) mod insert_node_into_wire;
pub(in crate::command) mod move_nodes;
pub(in crate::command) mod move_nodes_by;
pub(in crate::command) mod set_pin_value;
pub(in crate::command) mod splice_node_into_wire;

pub use add_node::AddNode;
pub use add_node_completing_wire::AddNodeCompletingWire;
pub use connect::Connect;
pub use delete::Delete;
pub use insert_node_into_wire::InsertNodeIntoWire;
pub use move_nodes::MoveNodes;
pub use move_nodes_by::MoveNodesBy;
pub use set_pin_value::SetPinValue;
pub use splice_node_into_wire::SpliceNodeIntoWire;

use super::require_nodes;
use crate::command::{Availability, CommandContext};
use crate::document::{Document, Edit, NodeId};
use egui_noodle::Wire;

/// The edits that put `wire` in place. Every input holds one wire, so the
/// input's current wire goes first - that is the command's job, not the
/// graph's (`egui-noodle` allows several) nor the edit's (which refuses).
/// Empty when the wire is already there.
fn connect_edits(document: &Document, wire: Wire<NodeId>) -> Vec<Edit> {
    if document.graph().wires().contains(&wire) {
        return Vec::new();
    }
    document
        .graph()
        .sources_of(wire.to)
        .map(|from| Edit::RemoveWire(Wire { from, to: wire.to }))
        .chain(std::iter::once(Edit::AddWire(wire)))
        .collect()
}

/// The edits that remove `nodes` with every wire touching them, plus `wires`,
/// then close the chains they sat in with `bridges`. Wires first, nodes after:
/// an edit removes only an isolated node.
fn delete_edits(
    document: &Document,
    nodes: &[NodeId],
    wires: &[Wire<NodeId>],
    bridges: &[Wire<NodeId>],
) -> Vec<Edit> {
    let mut edits = Vec::new();
    let mut removed_wires = Vec::new();
    for wire in document.graph().wires() {
        let touches_a_removed_node =
            nodes.contains(&wire.from.node) || nodes.contains(&wire.to.node);
        if (touches_a_removed_node || wires.contains(wire)) && !removed_wires.contains(wire) {
            removed_wires.push(*wire);
            edits.push(Edit::RemoveWire(*wire));
        }
    }
    edits.extend(
        nodes
            .iter()
            .filter(|node| document.graph().contains(**node))
            .map(|node| Edit::RemoveNode(*node)),
    );
    // A bridge lands on the input the removed node used to feed, which the
    // wires above just freed.
    edits.extend(bridges.iter().map(|bridge| Edit::AddWire(*bridge)));
    edits
}

/// Available only while the wire is still there.
fn require_wire(ctx: &CommandContext, wire: Wire<NodeId>) -> Availability {
    if ctx.document.graph().wires().contains(&wire) {
        Availability::Available
    } else {
        Availability::Unavailable {
            reason: "that wire is no longer in the graph".to_owned(),
        }
    }
}
