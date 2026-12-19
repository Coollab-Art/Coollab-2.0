//! The row of scene tabs above the canvas: click to show one, double-click to
//! rename it, right-click to rename or delete it, `+` to add one, asking
//! what it is made from. At its end, the toggle of the UiNodes' performance
//! badges. Below it, while the project has no scene, what to add.
//!
//! No `x` on a tab: it reads as closing a tab, which loses nothing, where it
//! would delete the scene (report `2026-12-09-94486b81`).

use crate::command::{CommandQueue, commands};
use crate::command_button::command_button_with;
use crate::document::{Document, SceneId};
use crate::widgets::{Renaming, context_menu, rename_in_place};
use egui::{Button, Ui};

pub(super) fn show(
    ui: &mut Ui,
    document: &Document,
    shown: Option<SceneId>,
    renaming: &mut Option<(SceneId, String)>,
    show_performance: bool,
    commands: &mut CommandQueue,
) {
    ui.horizontal(|ui| {
        for (id, scene) in document.authored_scenes() {
            match renaming {
                Some((renamed, name)) if *renamed == id => {
                    match rename_in_place(ui, name, scene.name(), 120.0) {
                        Renaming::Typing => {}
                        Renaming::Cancelled => *renaming = None,
                        Renaming::Renamed(name) => {
                            if !name.is_empty() {
                                commands.push(commands::scene::Rename { scene: id, name });
                            }
                            *renaming = None;
                        }
                    }
                }
                _ => {
                    let response = ui.selectable_label(Some(id) == shown, scene.name());
                    if response.double_clicked() {
                        *renaming = Some((id, scene.name().to_owned()));
                    } else if response.clicked() {
                        commands.push(commands::scene::Show { scene: id });
                    }
                    context_menu(&response, |ui| {
                        if ui.button("Rename").clicked() {
                            *renaming = Some((id, scene.name().to_owned()));
                            ui.close();
                        }
                        let delete = commands::scene::Delete { scene: id };
                        if command_button_with(ui, commands, Button::new("Delete"), delete)
                            .clicked()
                        {
                            ui.close();
                        }
                    });
                }
            }
        }
        ui.menu_button("+", |ui| {
            if add_scene_buttons(ui, commands) {
                ui.close();
            }
        })
        .response
        .on_hover_text("Add a scene");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let toggle = ui
                .selectable_label(show_performance, "Performance")
                .on_hover_text("Show on each node what it costs the preview");
            if toggle.clicked() {
                commands.push(commands::canvas::ShowPerformance {
                    shown: Some(!show_performance),
                });
            }
        });
    });
}

/// What the canvas shows while the project has no scene: the scenes to add.
pub(super) fn show_empty_project(ui: &mut Ui, commands: &mut CommandQueue) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() / 3.0);
        ui.weak("This project has no scene.");
        add_scene_buttons(ui, commands);
    });
}

/// A button adding each scene the user can add: whether one was clicked.
fn add_scene_buttons(ui: &mut Ui, commands: &mut CommandQueue) -> bool {
    let mut clicked = false;
    for scene in commands::scene::NewScene::offered() {
        let add = commands::scene::Add { scene };
        clicked |= command_button_with(ui, commands, Button::new(scene.label()), add).clicked();
    }
    clicked
}
