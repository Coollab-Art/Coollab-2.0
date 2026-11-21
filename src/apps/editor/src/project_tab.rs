//! The Project tab: the scenes the user brought into the project, filed under
//! their tags, then those they made. A scene brought in is dragged onto the
//! canvas to be placed. The simplest form of the project's browser, whose
//! design is still to come (`208-Project Assets.md`).

use crate::command::CommandQueue;
use crate::command::commands::{Placing, SceneToRun, asset, project, scene, table};
use crate::command_button::command_button;
use crate::document::{AssetFile, Document, EntryInProject, SceneId};
use crate::project::Origins;
use egui::{Button, Ui};
use std::collections::BTreeMap;
use std::sync::Arc;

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
        command_button::<table::New>(ui, commands, Button::new("New table"));
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("project_tab_scroll")
        .show(ui, |ui| {
            show_imported(ui, document, origins, commands);
            ui.add_space(8.0);
            ui.strong("Scenes you made");
            for (id, authored, _) in document.authored_scenes() {
                if ui.button(authored.name()).clicked() {
                    commands.push(scene::Show { scene: id });
                }
            }
        });
}

/// The imported scenes by tag - `None` first, for those with none - each
/// with its name: a scene under several tags is under each.
type ByTag = BTreeMap<Option<String>, Vec<(SceneId, String)>>;

/// Filed under their tags - a scene under several shows in each - those with
/// none first.
fn show_imported(ui: &mut Ui, document: &Document, origins: &Origins, commands: &mut CommandQueue) {
    let by_tag = imported_by_tag(ui, document);
    if by_tag.is_empty() {
        ui.weak("Nothing imported yet: import files, or drop them on the canvas.");
        return;
    }
    for (tag, scenes) in by_tag.iter() {
        let mut show_scenes = |ui: &mut Ui| {
            for (scene, name) in scenes {
                show_entry(
                    ui,
                    document,
                    origins,
                    commands,
                    (*scene, name),
                    tag.as_deref(),
                );
            }
        };
        match tag {
            None => show_scenes(ui),
            Some(tag) => {
                egui::CollapsingHeader::new(tag)
                    .default_open(true)
                    .show(ui, show_scenes);
            }
        }
    }
}

/// [`ByTag`] of `document`, filed again only when it changed.
fn imported_by_tag(ui: &Ui, document: &Document) -> Arc<ByTag> {
    let id = ui.id().with("project_tab_by_tag");
    let revision = document.revision();
    if let Some((filed_at, by_tag)) = ui.data(|data| data.get_temp::<(u64, Arc<ByTag>)>(id))
        && filed_at == revision
    {
        return by_tag;
    }
    let mut by_tag = ByTag::new();
    for (scene, scene_data) in document.imported_scenes() {
        let entry = (scene, scene_data.name().to_owned());
        for tag in scene_data.tags() {
            by_tag
                .entry(Some(tag.clone()))
                .or_default()
                .push(entry.clone());
        }
        if scene_data.tags().is_empty() {
            by_tag.entry(None).or_default().push(entry);
        }
    }
    let by_tag = Arc::new(by_tag);
    ui.data_mut(|data| data.insert_temp(id, (revision, by_tag.clone())));
    by_tag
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
    tag: Option<&str>,
) {
    ui.horizontal(|ui| {
        let id = egui::Id::new(("project_tab_entry", scene, tag));
        let refreshed_by = document
            .assets_of(scene)
            .into_iter()
            .find_map(|asset| document.asset(asset)?.refreshed_by.clone());
        let mut hover = "Drag it onto the canvas to place it".to_owned();
        if let Some(person) = refreshed_by {
            hover += &format!("\nIts file was last changed by {person}");
        }
        ui.dnd_drag_source(id, Placing::Scene(SceneToRun::Scene(scene)), |ui| {
            ui.label(name)
        })
        .response
        .on_hover_text(hover);
        let missing = document
            .assets_of(scene)
            .into_iter()
            .find(|asset| origins.missing.contains(asset));
        if let Some(asset) = missing {
            ui.colored_label(ui.visuals().error_fg_color, "missing")
                .on_hover_text("Its file is nowhere: show where it went");
            if ui.small_button("Locate...").clicked() {
                commands.push(asset::LocateDialog { asset });
            }
        }
        // A linked file teammates miss and this computer has.
        let missed_by_others = document.assets_of(scene).into_iter().find_map(|asset| {
            let missing = document.missing_for(asset)?;
            let is_linked = matches!(document.asset(asset)?.file, AssetFile::Linked { .. });
            (is_linked && !missing.is_empty() && !origins.missing.contains(&asset)).then(|| {
                (
                    asset,
                    missing.values().cloned().collect::<Vec<_>>().join(", "),
                )
            })
        });
        if let Some((asset, persons)) = missed_by_others
            && ui
                .small_button("Copy in")
                .on_hover_text(format!(
                    "{persons} miss its file: copy it into the project for them"
                ))
                .clicked()
        {
            commands.push(asset::CopyIn { asset });
        }
        if origins.updates.contains_key(&scene)
            && ui
                .small_button("Update")
                .on_hover_text("Its file changed: use the new version")
                .clicked()
        {
            commands.push(scene::UpdateFromOrigin { scene });
        }
        let mut follows = document
            .scene(scene)
            .is_some_and(EntryInProject::follows_origin);
        if ui
            .checkbox(&mut follows, "Follow")
            .on_hover_text("Take each new version of its file at once")
            .changed()
        {
            commands.push(scene::SetFollowsOrigin { scene, follows });
        }
    });
}
