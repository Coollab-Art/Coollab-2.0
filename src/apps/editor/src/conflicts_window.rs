//! The merge review: what this session and another changed at once, each
//! with both values, to keep the one the project kept or use the other
//! (`207-Project Document and Sync.md`). Shown while any is unsettled.

use crate::command::{CommandQueue, commands};
use crate::document::{Conflict, Document, Field};
use crate::widgets::{Enabled, add_enabled};
use loro::LoroValue;

/// What the conflicting field is, as the user knows it: "the position of
/// node blur.fs".
pub fn describe(document: &Document, field: &Field) -> String {
    let node_name = |node| {
        document.node(node).map_or_else(
            || "a deleted node".to_owned(),
            |node| format!("node {}", node.payload.name(&document.catalog())),
        )
    };
    match field {
        Field::NodePosition(node) => format!("the position of {}", node_name(*node)),
        Field::Node(node) => format!("what {} is", node_name(*node)),
        Field::PinValue(node, input) => {
            let pin = document
                .node(*node)
                .and_then(|placed| placed.payload.input_pin(*input))
                .map_or_else(|| "a pin".to_owned(), |pin| pin.name().to_owned());
            format!("{pin} on {}", node_name(*node))
        }
        Field::SceneName(scene) => format!(
            "the name of scene {}",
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
    commands: &mut CommandQueue,
) {
    let conflicts = document.conflicts();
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
    let (kept, other, other_whose) = match conflict.kept_mine {
        true => (
            &conflict.mine,
            &conflict.theirs,
            format!("{}'s", conflict.other),
        ),
        false => (&conflict.theirs, &conflict.mine, "yours".to_owned()),
    };
    let kept_whose = match conflict.kept_mine {
        true => "yours".to_owned(),
        false => format!("{}'s", conflict.other),
    };
    ui.label(format!("Kept: {kept_whose} - {}", short(kept)));
    ui.label(format!("Other: {other_whose} - {}", short(other)));
    ui.horizontal(|ui| {
        if ui.button("Keep").clicked() {
            commands.push(commands::conflicts::Keep { id });
        }
        let enabled = match conflict.edit_to_the_other() {
            Ok(Some(_)) => Enabled::Yes,
            _ => Enabled::No {
                why: "This change can only be kept: settle it by hand if the other version matters"
                    .to_owned(),
            },
        };
        if add_enabled(ui, enabled, egui::Button::new(format!("Use {other_whose}"))).clicked() {
            commands.push(commands::conflicts::UseOther { id });
        }
    });
}

/// A value as one short line: what it is, not all of it.
fn short(value: &LoroValue) -> String {
    const LONGEST: usize = 60;
    let text = match value {
        LoroValue::Null => "removed".to_owned(),
        value => serde_json::to_string(value).unwrap_or_default(),
    };
    match text.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}
