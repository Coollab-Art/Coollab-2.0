//! The merge review: what this session and another changed at once, each
//! with both values, to keep the one the project kept or use the other
//! (`207-Project Document and Sync.md`). Shown while any is unsettled.

use crate::command::{CommandQueue, commands};
use crate::document::{Conflict, Document, Field};
use crate::project::Session;
use crate::widgets::{Enabled, add_enabled};

/// What the conflicting field is, as the user knows it: "the position of
/// node blur.fs".
pub fn describe(document: &Document, field: &Field) -> String {
    let node_name = |node| {
        document.node(node).map_or_else(
            || "a deleted node".to_owned(),
            |node| format!("node {}", node.payload.name(document.entries())),
        )
    };
    match field {
        Field::NodePosition(node) => format!("the position of {}", node_name(*node)),
        Field::NodeEnabled(node) => format!("whether {} is enabled", node_name(*node)),
        Field::NodeFilter(node) => format!("the filter of {}", node_name(*node)),
        Field::NodeResolutionScale(node) => {
            format!("the resolution scale of {}", node_name(*node))
        }
        Field::NodeBake(node) => format!("the bake switch of {}", node_name(*node)),
        Field::NodeKind(node, key) => format!("the {key} of {}", node_name(*node)),
        Field::SlotValue(node, input) => {
            let slot = document
                .node(*node)
                .and_then(|placed| placed.payload.derived().scene_input(*input))
                .map_or_else(
                    || "an input".to_owned(),
                    |slot| slot.contract.id.to_string(),
                );
            format!("{slot} on {}", node_name(*node))
        }
        Field::SplitPin(node, pin) => {
            format!("whether {} on {} is split", pin.path, node_name(*node))
        }
        Field::SceneName(scene) => format!(
            "the name of scene {}",
            document
                .scene(*scene)
                .map_or("(deleted)", |scene| scene.name())
        ),
        Field::SceneResolutionScale(scene) => format!(
            "the resolution scale of scene {}",
            document
                .scene(*scene)
                .map_or("(deleted)", |scene| scene.name())
        ),
        Field::Other(path) => format!("another change ({path})"),
    }
}

pub fn show_conflicts_window(
    ctx: &egui::Context,
    document: &Document,
    session: &Session,
    commands: &mut CommandQueue,
) {
    let conflicts = session.conflicts();
    if conflicts.is_empty() {
        return;
    }
    egui::Window::new("Changed by both of you")
        .collapsible(true)
        .resizable(true)
        .show(ctx, |ui| {
            ui.label(
                "You and others changed these at the same time. The project kept one version of each: keep it, or use the other.",
            );
            ui.separator();
            for (id, conflict) in conflicts {
                show_conflict(ui, document, *id, conflict, commands);
                ui.separator();
            }
        });
}

fn show_conflict(
    ui: &mut egui::Ui,
    document: &Document,
    id: u64,
    conflict: &Conflict,
    commands: &mut CommandQueue,
) {
    ui.strong(describe(document, &conflict.field));
    let ((kept_whose, kept), (other_whose, other)) = conflict.kept_and_other();
    ui.label(format!("Kept: {kept_whose} - {kept}"));
    ui.label(format!("Other: {other_whose} - {other}"));
    ui.horizontal(|ui| {
        if ui.button("Keep").clicked() {
            commands.push(commands::conflicts::Keep { id });
        }
        let enabled = Enabled::when(
            conflict.use_other.is_some(),
            "This change can only be kept: settle it by hand if the other version matters",
        );
        if add_enabled(ui, enabled, egui::Button::new(format!("Use {other_whose}"))).clicked() {
            commands.push(commands::conflicts::UseOther { id });
        }
    });
}
