pub(in crate::command) mod add_card;
pub(in crate::command) mod set_active_card;
pub(in crate::command) mod set_transition;

pub use add_card::AddCard;
pub use set_active_card::SetActiveCard;
pub use set_transition::SetTransition;

use super::missing_definition;
use crate::command::{Availability, CommandContext};
use crate::document::NodeId;
use utils::Result;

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
        .ok_or_else(|| utils::internal_error!("node {node} is not a switcher"))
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
