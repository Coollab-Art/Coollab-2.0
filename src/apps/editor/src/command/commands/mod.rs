//! One file per command. Always written `commands::Foo` at the call site -
//! `AddNode` is both a command and an edit, and the module is what tells
//! them apart.

mod add_node;
mod add_node_completing_wire;
mod add_switcher_card;
mod batch;
mod connect;
mod delete;
mod dump_document;
mod end_edit;
mod insert_node_into_wire;
mod list_commands;
mod move_nodes;
mod move_nodes_by;
mod open_nodes_menu;
mod redo;
mod screenshot;
mod select;
mod set_switcher_active_card;
mod set_switcher_transition;
mod splice_node_into_wire;
mod status;
mod toggle_palette;
mod undo;

pub use add_node::AddNode;
pub use add_node_completing_wire::AddNodeCompletingWire;
pub use add_switcher_card::AddSwitcherCard;
pub use batch::Batch;
pub use connect::Connect;
pub use delete::Delete;
pub use dump_document::DumpDocument;
pub use end_edit::EndEdit;
pub use insert_node_into_wire::InsertNodeIntoWire;
pub use list_commands::ListCommands;
pub use move_nodes::MoveNodes;
pub use move_nodes_by::MoveNodesBy;
pub use open_nodes_menu::OpenNodesMenu;
pub use redo::Redo;
pub use screenshot::Screenshot;
pub use select::Select;
pub use set_switcher_active_card::SetSwitcherActiveCard;
pub use set_switcher_transition::SetSwitcherTransition;
pub use splice_node_into_wire::SpliceNodeIntoWire;
pub use status::{Status, build_identity};
pub use toggle_palette::TogglePalette;
pub use undo::Undo;

use crate::command::{Availability, Command, CommandContext};
use crate::document::{Document, Edit, NodeId};
use compiler_frontend::nodeslib::NodeDefinitionId;
use egui_noodle::Wire;
use utils::Result;

/// Every command the palette offers: the ones that take no arguments, since
/// the palette has none to give. `AddNode` is not here - `OpenNodesMenu` is,
/// and collects the arguments. One line per command; adding one here is
/// part of adding a command.
pub fn palette_commands() -> Vec<Box<dyn Command>> {
    vec![
        Box::new(Undo),
        Box::new(Redo),
        Box::new(OpenNodesMenu {
            context: crate::node_graph::NodesMenuContext::Place,
            at: None,
        }),
        Box::new(TogglePalette),
        Box::new(Status),
    ]
}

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

/// Available only while every node named is in the document.
fn require_nodes<'a>(
    ctx: &CommandContext,
    nodes: impl IntoIterator<Item = &'a NodeId>,
) -> Availability {
    match nodes
        .into_iter()
        .find(|node| !ctx.document.graph().contains(**node))
    {
        Some(missing) => Availability::Unavailable {
            reason: format!("node {missing} is no longer in the graph"),
        },
        None => Availability::Available,
    }
}

/// The switcher at `node`, for a command that only makes sense on one.
/// `require_switcher` refuses first, so reaching the `Err` is a bug.
fn switcher_at<'a>(
    ctx: &'a CommandContext,
    node: NodeId,
) -> Result<&'a crate::node_graph::SwitcherNode> {
    ctx.document
        .graph()
        .node(node)
        .and_then(|placed| placed.payload.switcher())
        .ok_or_else(|| utils::internal!("node {node} is not a switcher"))
}

/// Available only while `node` is a switcher still in the document.
fn require_switcher(ctx: &CommandContext, node: NodeId) -> Availability {
    match ctx
        .document
        .graph()
        .node(node)
        .map(|placed| &placed.payload)
    {
        Some(payload) if payload.switcher().is_some() => Availability::Available,
        Some(_) => Availability::Unavailable {
            reason: format!("node {node} is not a switcher"),
        },
        None => Availability::Unavailable {
            reason: format!("node {node} is no longer in the graph"),
        },
    }
}

/// What every command that names a library node answers when it is not there.
fn missing_definition(definition: &NodeDefinitionId) -> Availability {
    Availability::Unavailable {
        reason: format!(
            "no node named {} in the library - check the file exists under res/Nodes",
            definition.name
        ),
    }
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
