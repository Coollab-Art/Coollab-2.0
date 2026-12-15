use crate::document::{Document, NodeId};
use egui_extras::{Column, TableBuilder};
use runtime::{AppliedWrite, ValueKey, ValueStore};
use std::time::Duration;

/// The last writes the preview's steps applied to its values, newest first:
/// which value, what to, and who wrote it.
pub fn show_value_changes(ui: &mut egui::Ui, values: Option<&ValueStore>, document: &Document) {
    // A write is seen on the frame after it lands.
    ui.ctx().request_repaint_after(Duration::from_millis(250));
    let Some(values) = values else {
        ui.label("Nothing is compiled yet.");
        return;
    };
    let writes: Vec<&AppliedWrite> = values.applied_writes().rev().collect();
    if writes.is_empty() {
        ui.label("No value changed since the preview compiled.");
        return;
    }
    TableBuilder::new(ui)
        .striped(true)
        .column(Column::auto())
        .column(Column::auto().resizable(true))
        .column(Column::remainder().clip(true))
        .column(Column::auto())
        .header(20.0, |mut header| {
            for title in ["Ago", "Value of", "Set to", "By"] {
                header.col(|ui| {
                    ui.strong(title);
                });
            }
        })
        .body(|body| {
            body.rows(18.0, writes.len(), |mut row| {
                let write = writes[row.index()];
                row.col(|ui| {
                    ui.label(format!("{:.1} s", write.applied_at.elapsed().as_secs_f64()));
                });
                row.col(|ui| {
                    ui.label(describe_key(&write.key, document));
                });
                row.col(|ui| {
                    ui.label(format!("{:?}", write.value));
                });
                row.col(|ui| {
                    ui.label(write.origin.to_string());
                });
            });
        });
}

/// `key` as the user names what it is the value of: the input of a UiNode
/// by their names, when the document still has them.
fn describe_key(key: &ValueKey, document: &Document) -> String {
    match key {
        ValueKey::AuthoredValue {
            scene,
            of: node,
            slot,
        } => {
            let node_name = document
                .node(NodeId::from_authored(*node))
                .map(|placed| placed.payload.name(document.entries()));
            let scene_name = document.scene(*scene).map(|scene| scene.name());
            match (node_name, scene_name) {
                (Some(node_name), Some(scene_name)) => {
                    format!("{node_name}: {slot} (in {scene_name})")
                }
                _ => key.to_string(),
            }
        }
        ValueKey::Shared(_) | ValueKey::BuiltIn(_) => key.to_string(),
    }
}
