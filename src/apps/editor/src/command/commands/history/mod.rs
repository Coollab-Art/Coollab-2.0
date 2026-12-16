pub(in crate::command) mod batch;
pub(in crate::command) mod end_entry;
pub(in crate::command) mod redo;
pub(in crate::command) mod undo;
pub(in crate::command) mod undo_if_last;

pub use batch::Batch;
pub use end_entry::EndEntry;
pub use redo::Redo;
pub use undo::Undo;
pub use undo_if_last::UndoIfLast;

use crate::command::CommandContext;
use crate::document::{Changes, HolderId, NodeId, SceneId};
use egui_noodle::Selection;

/// Shows the scene an undo or a redo edited and selects the UiNodes it edited
/// there, so the user sees what it did: with teammates, it can be a change
/// they did not just make. Not the UiNodes it only rewired: undoing the
/// delete of `B` out of `A -> B -> C` selects `B` alone. Leaves the selection
/// alone when it only deleted or rewired.
// TODO(Multi-User) also bring them into view when they are off-screen
// (`209-Undo Scope and Drag Preview.md`). Not `canvas.focus` as it is: it
// frames the layout of the frame before, where a UiNode the undo moved or
// brought back is not yet, and it moves the view even when they are visible.
fn show_changes(ctx: &mut CommandContext, mut changes: Changes) {
    // Present: not the UiNodes it removed.
    for nodes in changes.edited.values_mut() {
        nodes.retain(|node| ctx.document.scene_of(*node).is_some());
    }
    let is_graph = |scene: &SceneId| ctx.document.scene_graph(*scene).is_some();
    let scene = (changes.edited.iter())
        .find(|(_, nodes)| !nodes.is_empty())
        .map(|(scene, _)| *scene)
        .or_else(|| changes.edited.keys().copied().find(is_graph))
        .or_else(|| changes.scenes.iter().copied().find(is_graph));
    let Some(scene) = scene else {
        return;
    };
    ctx.node_graph.show_scene(scene);
    let Some(edited) = changes.edited.remove(&scene) else {
        return;
    };
    // Of a Switcher, its clips and layers: what its grid selects.
    let in_switcher = ctx.document.switcher(scene).is_some();
    let nodes: Vec<NodeId> = (edited.iter().filter_map(|holder| holder.node()))
        .filter(|node| !in_switcher || ctx.document.nested_at(*node).is_none())
        .collect();
    let layer = edited.iter().find_map(|holder| match holder {
        HolderId::Layer(layer) => Some(*layer),
        HolderId::Node(_) => None,
    });
    match layer {
        // A layer edited alone: what the grid selects of it.
        Some(layer) if nodes.is_empty() => ctx.node_graph.select_layer(layer),
        _ if !nodes.is_empty() => {
            ctx.node_graph
                .set_selection(ctx.document, Selection::of_nodes(nodes));
        }
        _ => {}
    }
}
