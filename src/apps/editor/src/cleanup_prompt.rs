//! What the project holds and nothing uses, for the user to tick what to
//! remove: the files they imported, the scenes they made, and in one line the
//! library copies and files nothing names (`208-Project Assets.md`).

use crate::command::CommandQueue;
use crate::command::commands::project;
use crate::document::{AssetId, Document, SceneId};
use std::collections::{BTreeMap, BTreeSet};

/// The open cleanup: the size of each asset's file, measured when it opened,
/// and what the user ticked. What is unused is read from the document each
/// frame, so an edit meanwhile shows.
pub struct Cleanup {
    pub sizes: BTreeMap<AssetId, u64>,
    ticked: BTreeSet<SceneId>,
    /// The library copies and the files nothing names: ticked by default.
    remove_the_rest: bool,
}

impl Cleanup {
    pub fn new(sizes: BTreeMap<AssetId, u64>) -> Self {
        Self {
            sizes,
            ticked: BTreeSet::new(),
            remove_the_rest: true,
        }
    }
}

pub fn show_cleanup_prompt(
    ctx: &egui::Context,
    cleanup: &mut Option<Cleanup>,
    document: &Document,
    shown_scene: Option<SceneId>,
    commands: &mut CommandQueue,
) {
    let Some(open) = cleanup else {
        return;
    };
    let unused = document.unused();
    let catalog = document.catalog();
    // Apart from what the dialog changes, so both can be borrowed at once.
    let sizes = open.sizes.clone();
    let size_of = |scene: SceneId| -> u64 {
        document
            .assets_of(scene)
            .iter()
            .filter_map(|asset| sizes.get(asset))
            .sum()
    };
    let mut done = false;
    let response = egui::Modal::new(egui::Id::new("cleanup_prompt")).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.heading("Clean up the project");
        ui.strong("Files you imported");
        if unused.imported.is_empty() {
            ui.weak("All in use.");
        }
        for scene in &unused.imported {
            let mut ticked = open.ticked.contains(scene);
            let label = format!("{} ({})", catalog.name(*scene), megabytes(size_of(*scene)));
            if ui.checkbox(&mut ticked, label).changed() {
                toggle(&mut open.ticked, *scene, ticked);
            }
        }
        ui.add_space(6.0);
        ui.strong("Scenes you made");
        // Nothing can use a scene of the user's yet: each is listed, but the
        // one shown.
        // TODO(Scene) list only those no other scene uses, once scenes can be
        // used by others (the shared runtime plan).
        for (scene, authored) in document.scenes() {
            if Some(scene) == shown_scene {
                continue;
            }
            let mut ticked = open.ticked.contains(&scene);
            if ui.checkbox(&mut ticked, authored.name()).changed() {
                toggle(&mut open.ticked, scene, ticked);
            }
        }
        ui.add_space(6.0);
        let rest_size: u64 = unused
            .assets
            .iter()
            .filter(|asset| {
                !unused
                    .imported
                    .iter()
                    .any(|scene| document.assets_of(*scene).contains(asset))
            })
            .filter_map(|asset| sizes.get(asset))
            .sum();
        ui.checkbox(
            &mut open.remove_the_rest,
            format!(
                "{} unused library nodes, and the files nothing uses ({})",
                unused.library.len(),
                megabytes(rest_size)
            ),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Remove").clicked() {
                commands.push(clean_up(document, &unused, open));
                done = true;
            }
            if ui.button("Cancel").clicked() {
                done = true;
            }
        });
    });
    if done || response.should_close() {
        *cleanup = None;
    }
}

/// What removing the ticked scenes - and the rest, if ticked - removes: each
/// scene, and the files only those scenes use.
fn clean_up(
    document: &Document,
    unused: &crate::document::Unused,
    cleanup: &Cleanup,
) -> project::CleanUp {
    let mut scenes: Vec<SceneId> = cleanup.ticked.iter().copied().collect();
    if cleanup.remove_the_rest {
        scenes.extend(&unused.library);
    }
    let kept_imported: Vec<SceneId> = unused
        .imported
        .iter()
        .filter(|scene| !cleanup.ticked.contains(scene))
        .copied()
        .collect();
    let removed_with_scenes: BTreeSet<AssetId> = scenes
        .iter()
        .flat_map(|scene| document.assets_of(*scene))
        .collect();
    let assets = unused
        .assets
        .iter()
        .filter(|asset| {
            let kept = kept_imported
                .iter()
                .any(|scene| document.assets_of(*scene).contains(asset));
            !kept && (cleanup.remove_the_rest || removed_with_scenes.contains(asset))
        })
        .copied()
        .collect();
    project::CleanUp { scenes, assets }
}

fn toggle(ticked: &mut BTreeSet<SceneId>, scene: SceneId, on: bool) {
    if on {
        ticked.insert(scene);
    } else {
        ticked.remove(&scene);
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}
