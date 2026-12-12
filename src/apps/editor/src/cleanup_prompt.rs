//! What the project holds and nothing uses, for the user to tick what to
//! remove: the files they imported, the scenes they made, and in one line the
//! library copies and files nothing names (`208-Project Assets.md`).

use crate::command::CommandQueue;
use crate::command::commands::project;
use crate::document::{AssetId, Document, SceneId, Unused};
use std::collections::{BTreeMap, BTreeSet};
use utils::format_file_size;

/// The open cleanup: the size of each asset's file, measured when it opened,
/// and what the user ticked. What is unused follows the document, so an edit
/// meanwhile shows.
pub struct Cleanup {
    sizes: BTreeMap<AssetId, u64>,
    ticked: BTreeSet<SceneId>,
    /// The library copies and the files nothing names: ticked by default.
    remove_the_rest: bool,
    /// What the document's revision it was read at holds unused.
    listed: Option<(u64, Listed)>,
}

/// What is unused, as the dialog lists it.
struct Listed {
    unused: Unused,
    /// Each unused import, labelled with its name and size.
    imported: Vec<(SceneId, String)>,
    /// The assets of the unused imports: removed only with them.
    of_imported: BTreeSet<AssetId>,
    /// The size of the files nothing names, and of those of the unused
    /// library copies.
    rest_size_in_bytes: u64,
}

impl Cleanup {
    pub fn new(sizes: BTreeMap<AssetId, u64>) -> Self {
        Self {
            sizes,
            ticked: BTreeSet::new(),
            remove_the_rest: true,
            listed: None,
        }
    }

    /// Reads what `document` holds unused again, when it changed.
    fn refresh(&mut self, document: &Document) {
        let revision = document.revision();
        if self
            .listed
            .as_ref()
            .is_none_or(|(listed_at, _)| *listed_at != revision)
        {
            self.listed = Some((revision, Listed::of(document, &self.sizes)));
        }
    }
}

impl Listed {
    fn of(document: &Document, sizes: &BTreeMap<AssetId, u64>) -> Self {
        let unused = document.unused();
        let size_of = |assets: &[AssetId]| -> u64 {
            assets.iter().filter_map(|asset| sizes.get(asset)).sum()
        };
        let mut of_imported = BTreeSet::new();
        let imported = unused
            .imported
            .iter()
            .map(|scene| {
                let assets = document.assets_of(*scene);
                of_imported.extend(assets.iter().copied());
                let name = document.scene(*scene).map_or("", |scene| scene.name());
                (
                    *scene,
                    format!("{name} ({})", format_file_size(size_of(&assets))),
                )
            })
            .collect();
        let rest: Vec<AssetId> = unused
            .assets
            .iter()
            .filter(|asset| !of_imported.contains(asset))
            .copied()
            .collect();
        Self {
            rest_size_in_bytes: size_of(&rest),
            unused,
            imported,
            of_imported,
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
    open.refresh(document);
    let Cleanup {
        ticked,
        remove_the_rest,
        listed: Some((_, listed)),
        ..
    } = open
    else {
        return;
    };
    let mut done = false;
    let response = egui::Modal::new(egui::Id::unique("cleanup_prompt")).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.heading("Clean up the project");
        ui.strong("Files you imported");
        if listed.imported.is_empty() {
            ui.weak("All in use.");
        }
        for (scene, label) in &listed.imported {
            let mut is_ticked = ticked.contains(scene);
            if ui.checkbox(&mut is_ticked, label).changed() {
                toggle(ticked, *scene, is_ticked);
            }
        }
        ui.add_space(6.0);
        ui.strong("Scenes you made");
        // Nothing can use a scene of the user's yet: each is listed, but the
        // one shown.
        // TODO(Scene) list only those no other scene uses, once scenes can be
        // used by others (the shared runtime plan).
        for (scene, authored, _) in document.authored_scenes() {
            if Some(scene) == shown_scene {
                continue;
            }
            let mut is_ticked = ticked.contains(&scene);
            if ui.checkbox(&mut is_ticked, authored.name()).changed() {
                toggle(ticked, scene, is_ticked);
            }
        }
        ui.add_space(6.0);
        ui.checkbox(
            remove_the_rest,
            format!(
                "{} unused library nodes, and the files nothing uses ({})",
                listed.unused.library.len(),
                format_file_size(listed.rest_size_in_bytes)
            ),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Remove").clicked() {
                commands.push(clean_up(document, listed, ticked, *remove_the_rest));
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
    listed: &Listed,
    ticked: &BTreeSet<SceneId>,
    remove_the_rest: bool,
) -> project::CleanUp {
    let mut scenes: Vec<SceneId> = ticked.iter().copied().collect();
    if remove_the_rest {
        scenes.extend(&listed.unused.library);
    }
    let removed_with_scenes: BTreeSet<AssetId> = scenes
        .iter()
        .flat_map(|scene| document.assets_of(*scene))
        .collect();
    let kept_with_imports: BTreeSet<AssetId> = listed
        .unused
        .imported
        .iter()
        .filter(|scene| !ticked.contains(scene))
        .flat_map(|scene| document.assets_of(*scene))
        .collect();
    let assets = listed
        .unused
        .assets
        .iter()
        .filter(|asset| {
            let is_rest = !listed.of_imported.contains(asset);
            !kept_with_imports.contains(asset)
                && (removed_with_scenes.contains(asset) || (remove_the_rest && is_rest))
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
