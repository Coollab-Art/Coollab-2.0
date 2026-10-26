pub(in crate::command) mod batch;
pub(in crate::command) mod end_entry;
pub(in crate::command) mod redo;
pub(in crate::command) mod undo;

pub use batch::Batch;
pub use end_entry::EndEntry;
pub use redo::Redo;
pub use undo::Undo;

use crate::command::CommandContext;
use crate::document::NodeId;
use std::collections::BTreeSet;

/// Selects the nodes an undo or a redo changed, so the user sees what it did:
/// with teammates, it can be a change they did not just make. Leaves the
/// selection alone when it only deleted.
// TODO(Multi-User) also bring them into view when they are off-screen
// (`209-Undo Scope and Drag Preview.md`). Not `canvas.focus` as it is: it
// frames the layout of the frame before, where a node the undo moved or
// brought back is not yet, and it moves the view even when they are visible.
fn show_changed_nodes(ctx: &mut CommandContext, touched: BTreeSet<NodeId>) {
    let changed: BTreeSet<NodeId> = touched
        .into_iter()
        .filter(|id| ctx.document.graph().contains(*id))
        .collect();
    if !changed.is_empty() {
        ctx.node_graph.set_selection(changed);
    }
}
