pub(in crate::command) mod batch;
pub(in crate::command) mod end_entry;
pub(in crate::command) mod redo;
pub(in crate::command) mod undo;

pub use batch::Batch;
pub use end_entry::EndEntry;
pub use redo::Redo;
pub use undo::Undo;

use crate::command::CommandContext;
use crate::document::{Changes, NodeId};
use egui_noodle::Selection;
use std::collections::BTreeSet;

/// Shows the scene an undo or a redo changed and selects the UiNodes it changed
/// there, so the user sees what it did: with teammates, it can be a change
/// they did not just make. Leaves the selection alone when it only deleted.
// TODO(Multi-User) also bring them into view when they are off-screen
// (`209-Undo Scope and Drag Preview.md`). Not `canvas.focus` as it is: it
// frames the layout of the frame before, where a UiNode the undo moved or
// brought back is not yet, and it moves the view even when they are visible.
fn show_changes(ctx: &mut CommandContext, changes: Changes) {
    let scene = changes
        .nodes
        .iter()
        .find_map(|node| ctx.document.scene_of(*node))
        .or_else(|| {
            changes
                .scenes
                .iter()
                .copied()
                .find(|scene| ctx.document.scene_graph(*scene).is_some())
        });
    let Some(scene) = scene else {
        return;
    };
    ctx.node_graph.show_scene(scene);
    let changed: BTreeSet<NodeId> = changes
        .nodes
        .into_iter()
        .filter(|node| ctx.document.scene_of(*node) == Some(scene))
        .collect();
    if !changed.is_empty() {
        ctx.node_graph.set_selection(Selection::of_nodes(changed));
    }
}
