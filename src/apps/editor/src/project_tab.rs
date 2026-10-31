//! The Project tab: the scenes the user brought into the project, filed under
//! their tags, then those they made. A scene brought in is dragged onto the
//! canvas to be placed. The simplest form of the project's browser, whose
//! design is still to come (`208-Project Assets.md`).

use crate::command::CommandQueue;
use crate::command::commands::{Placing, asset, project, scene};
use crate::command_button::command_button;
use crate::document::{AssetId, Document, SceneId};
use crate::project::Origins;
use egui::{Button, Ui};
use std::collections::BTreeMap;

pub fn show_project_tab(
    ui: &mut Ui,
    document: &Document,
    origins: &Origins,
    commands: &mut CommandQueue,
) {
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
            show_imported(ui, document, origins, commands);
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
fn show_imported(ui: &mut Ui, document: &Document, origins: &Origins, commands: &mut CommandQueue) {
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
                show_entry(ui, document, origins, commands, (scene, name), tag);
            }
        } else {
            egui::CollapsingHeader::new(tag)
                .default_open(true)
                .show(ui, |ui| {
                    for (scene, name) in scenes {
                        show_entry(ui, document, origins, commands, (scene, name), tag);
                    }
                });
        }
    }
}

/// One scene: dragged onto the canvas to place it, with what it needs - its
/// file missing, a newer version of it - and whether it follows its file.
/// `tag` separates the widget ids of a scene shown under several tags.
fn show_entry(
    ui: &mut Ui,
    document: &Document,
    origins: &Origins,
    commands: &mut CommandQueue,
    (scene, name): (SceneId, &str),
    tag: &str,
) {
    ui.horizontal(|ui| {
        let id = egui::Id::new(("project_tab_entry", scene, tag));
        ui.dnd_drag_source(id, Placing::Project { scene }, |ui| ui.label(name))
            .response
            .on_hover_text("Drag it onto the canvas to place it");
        let missing: Vec<AssetId> = document
            .assets_of(scene)
            .into_iter()
            .filter(|asset| origins.missing.contains(asset))
            .collect();
        if let Some(asset) = missing.first() {
            ui.colored_label(ui.visuals().error_fg_color, "missing")
                .on_hover_text("Its file is nowhere: show where it went");
            if ui.small_button("Locate...").clicked() {
                commands.push(asset::LocateDialog { asset: *asset });
            }
        }
        if origins.updates.contains_key(&scene)
            && ui
                .small_button("Update")
                .on_hover_text("Its file changed: use the new version")
                .clicked()
        {
            commands.push(scene::UpdateFromOrigin { scene });
        }
        let mut follows = document.follows_origin(scene);
        if ui
            .checkbox(&mut follows, "Follow")
            .on_hover_text("Take each new version of its file at once")
            .changed()
        {
            commands.push(scene::SetFollowsOrigin { scene, follows });
        }
    });
}
