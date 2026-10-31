//! The Project tab: the scenes the user brought into the project, filed under
//! their tags, then those they made. A scene brought in is dragged onto the
//! canvas to be placed. The simplest form of the project's browser, whose
//! design is still to come (`208-Project Assets.md`).

use crate::command::CommandQueue;
use crate::command::commands::{Placing, project, scene};
use crate::command_button::command_button;
use crate::document::{Document, SceneId};
use egui::{Button, Ui};
use std::collections::BTreeMap;

pub fn show_project_tab(ui: &mut Ui, document: &Document, commands: &mut CommandQueue) {
    ui.horizontal(|ui| {
        command_button::<project::ImportDialog>(ui, commands, Button::new("Import files..."));
        command_button::<project::ImportFolderDialog>(
            ui,
            commands,
            Button::new("Import a folder..."),
        );
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("project_tab_scroll")
        .show(ui, |ui| {
            show_imported(ui, document);
            ui.add_space(8.0);
            ui.strong("Scenes you made");
            for (id, authored) in document.scenes() {
                if ui.button(authored.name()).clicked() {
                    commands.push(scene::Show { scene: id });
                }
            }
        });
}

/// Filed under their tags - a scene under several shows in each - those with
/// none first.
fn show_imported(ui: &mut Ui, document: &Document) {
    let catalog = document.catalog();
    let imported = catalog.imported();
    if imported.is_empty() {
        ui.weak("Nothing imported yet: import files, or drop them on the canvas.");
        return;
    }
    let mut by_tag: BTreeMap<&str, Vec<(SceneId, &str)>> = BTreeMap::new();
    for (scene, name, _) in &imported {
        let tags = document.tags(*scene).into_iter().flatten();
        let mut tagged = false;
        for tag in tags {
            by_tag.entry(tag.as_str()).or_default().push((*scene, name));
            tagged = true;
        }
        if !tagged {
            by_tag.entry("").or_default().push((*scene, name));
        }
    }
    for (tag, scenes) in by_tag {
        if tag.is_empty() {
            for (scene, name) in scenes {
                show_entry(ui, scene, name, tag);
            }
        } else {
            egui::CollapsingHeader::new(tag)
                .default_open(true)
                .show(ui, |ui| {
                    for (scene, name) in scenes {
                        show_entry(ui, scene, name, tag);
                    }
                });
        }
    }
}

/// `tag` separates the widget ids of a scene shown under several tags.
fn show_entry(ui: &mut Ui, scene: SceneId, name: &str, tag: &str) {
    let id = egui::Id::new(("project_tab_entry", scene, tag));
    ui.dnd_drag_source(id, Placing::Project { scene }, |ui| ui.label(name))
        .response
        .on_hover_text("Drag it onto the canvas to place it");
}
