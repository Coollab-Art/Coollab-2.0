//! The row of scene tabs above the canvas: click to show one, double-click to
//! rename it, `x` to delete it, `+` to add one, asking its kind. At its end,
//! the toggle of the UiNodes' performance badges.

use crate::command::{CommandQueue, commands};
use crate::document::{AuthoredSceneSpec, Document, SceneId};
use compiler::particles::Dimension;
use egui::{Key, Ui};

pub(super) fn show(
    ui: &mut Ui,
    document: &Document,
    shown: SceneId,
    renaming: &mut Option<(SceneId, String)>,
    show_performance: bool,
    commands: &mut CommandQueue,
) {
    let can_delete = document.authored_scene_count() > 1;
    ui.horizontal(|ui| {
        for (id, scene, _) in document.authored_scenes() {
            match renaming {
                Some((renamed, name)) if *renamed == id => {
                    let response = ui.add(egui::TextEdit::singleline(name).desired_width(120.0));
                    response.request_focus();
                    if ui.input(|input| input.key_pressed(Key::Escape)) {
                        *renaming = None;
                    } else if response.lost_focus() {
                        if !name.trim().is_empty() && name != scene.name() {
                            commands.push(commands::scene::Rename {
                                scene: id,
                                name: name.trim().to_owned(),
                            });
                        }
                        *renaming = None;
                    }
                }
                _ => {
                    let response = ui.selectable_label(id == shown, scene.name());
                    if response.double_clicked() {
                        *renaming = Some((id, scene.name().to_owned()));
                    } else if response.clicked() {
                        commands.push(commands::scene::Show { scene: id });
                    }
                }
            }
            if can_delete
                && ui
                    .small_button("x")
                    .on_hover_text(format!("Delete {}", scene.name()))
                    .clicked()
            {
                commands.push(commands::scene::Delete { scene: id });
            }
        }
        ui.menu_button("+", |ui| {
            for spec in [
                AuthoredSceneSpec::Graph,
                // TODO(Particles) a 3D particle scene, once a 3D renderer draws one.
                AuthoredSceneSpec::Particles {
                    dimension: Dimension::Two,
                },
            ] {
                if ui.button(spec.kind().label()).clicked() {
                    commands.push(commands::scene::Add { spec });
                    ui.close();
                }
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
