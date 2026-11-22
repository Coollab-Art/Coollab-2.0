//! The shown scene's properties, with nothing selected: its name, and what
//! the nodes menu files and finds it by - its categories, suggested from the
//! entries sharing its spots in the menu, and its keywords.

use crate::command::CommandQueue;
use crate::command::commands::scene;
use crate::document::{Document, EntryInProject, SceneId};
use crate::placeable;
use crate::widgets::{cached, chips_field, text_field_committed_on_blur};
use coollab_scenes::{EntrySpot, GroupBox, SceneLibrary};
use egui::Ui;
use scene_format::EntryMetadata;
use std::collections::BTreeMap;
use std::sync::Arc;

pub fn show_scene(
    ui: &mut Ui,
    document: &Document,
    library: &SceneLibrary,
    id: SceneId,
    commands: &mut CommandQueue,
) {
    let Some(shown) = document.scene(id) else {
        return;
    };
    ui.heading("Scene");
    name_field(ui, shown, id, commands);
    let metadata = shown.metadata();
    let set_metadata = |metadata: EntryMetadata| scene::SetMetadata {
        scene: id,
        metadata,
    };
    ui.label("Categories");
    let suggestions_id = ui.id().with("category_suggestions");
    let ctx = ui.ctx().clone();
    let suggest = || {
        let key = (document.revision(), library.revision(), id);
        cached(&ctx, suggestions_id, key, || {
            Arc::new(category_suggestions(document, library, id))
        })
    };
    if let Some(categories) = chips_field(
        ui,
        ("categories", id),
        &metadata.categories,
        suggest,
        "Add a category",
    ) {
        commands.push(set_metadata(EntryMetadata {
            categories,
            ..metadata.clone()
        }));
    }
    ui.label("Keywords");
    if let Some(keywords) = chips_field(
        ui,
        ("keywords", id),
        &metadata.keywords,
        Arc::default,
        "Add a keyword",
    ) {
        commands.push(set_metadata(EntryMetadata {
            keywords,
            ..metadata.clone()
        }));
    }
    let in_name = metadata.keywords_in_name(shown.name());
    if !in_name.is_empty() {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!(
                "Already found by its name: {}. A keyword is another word a search would use",
                in_name.join(", ")
            ),
        );
    }
}

/// The scene's name, renamed once the field loses the keyboard.
fn name_field(ui: &mut Ui, shown: &EntryInProject, id: SceneId, commands: &mut CommandQueue) {
    let draft_id = ui.id().with(("scene_name", id));
    let (_, committed) = text_field_committed_on_blur(ui, draft_id, shown.name(), "Name");
    if let Some(name) = committed.filter(|name| !name.is_empty()) {
        commands.push(scene::Rename { scene: id, name });
    }
}

/// The categories of the entries sharing one of the scene's spots in the
/// nodes menu - its main tab and secondary tab - most used first.
fn category_suggestions(document: &Document, library: &SceneLibrary, id: SceneId) -> Vec<String> {
    let spots = (document.entries().spots.get(&id)).map_or(&[][..], Vec::as_slice);
    let shares_a_spot = |other: &EntrySpot| {
        (spots.iter()).any(|spot| {
            spot.main_tab == other.main_tab && spot.secondary_tab == other.secondary_tab
        })
    };
    let mut counted: BTreeMap<String, usize> = BTreeMap::new();
    for entry in placeable::entries(document, library, id) {
        for spot in entry.spots.iter().filter(|spot| shares_a_spot(spot)) {
            if let Some(GroupBox::Category(category)) = &spot.group_box {
                *counted.entry(category.clone()).or_default() += 1;
            }
        }
    }
    let mut suggestions: Vec<(String, usize)> = counted.into_iter().collect();
    suggestions.sort_by(|(_, a), (_, b)| b.cmp(a));
    suggestions
        .into_iter()
        .map(|(category, _)| category)
        .collect()
}
