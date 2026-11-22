//! The shown scene's properties, with nothing selected: its name, and what
//! the nodes menu files and finds it by - its categories, suggested from the
//! entries sharing its place in the menu, and its keywords.

use crate::command::CommandQueue;
use crate::command::commands::scene;
use crate::document::{Document, SceneId};
use crate::placeable;
use crate::widgets::{open_set_field, text_field};
use coollab_scenes::{EntrySpot, GroupBox, SceneLibrary};
use egui::Ui;
use scene_format::EntryMetadata;
use std::collections::BTreeMap;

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
    let name_id = ui.id().with(("scene_name", id));
    let mut name: String = ui
        .data(|data| data.get_temp(name_id))
        .unwrap_or_else(|| shown.name().to_owned());
    let field = text_field(ui, egui::TextEdit::singleline(&mut name), "Name");
    if field.lost_focus() && name.trim() != shown.name() && !name.trim().is_empty() {
        commands.push(scene::Rename {
            scene: id,
            name: name.trim().to_owned(),
        });
    }
    match field.has_focus() {
        true => ui.data_mut(|data| {
            data.insert_temp(name_id, name);
        }),
        false => ui.data_mut(|data| {
            data.remove::<String>(name_id);
        }),
    }
    let metadata = shown.metadata();
    let set = |metadata: EntryMetadata| scene::SetMetadata {
        scene: id,
        metadata,
    };
    ui.label("Categories");
    // Worked out again only when the document or the library changed.
    let key = (document.revision(), library.revision(), id);
    let cache_id = ui.id().with("category_suggestions");
    let cached: Option<((u64, u64, SceneId), Vec<String>)> =
        ui.data(|data| data.get_temp(cache_id));
    let suggestions = match cached {
        Some((cached_key, suggestions)) if cached_key == key => suggestions,
        _ => {
            let suggestions = category_suggestions(document, library, id);
            ui.data_mut(|data| data.insert_temp(cache_id, (key, suggestions.clone())));
            suggestions
        }
    };
    if let Some(categories) = open_set_field(
        ui,
        ("categories", id),
        &metadata.categories,
        &suggestions,
        "Add a category",
    ) {
        commands.push(set(EntryMetadata {
            categories,
            ..metadata.clone()
        }));
    }
    ui.label("Keywords");
    if let Some(keywords) = open_set_field(
        ui,
        ("keywords", id),
        &metadata.keywords,
        &[],
        "Add a keyword",
    ) {
        commands.push(set(EntryMetadata {
            keywords,
            ..metadata.clone()
        }));
    }
}

/// The categories of the entries sharing the scene's place in the nodes
/// menu - its main tab and secondary tab - most used first.
fn category_suggestions(document: &Document, library: &SceneLibrary, id: SceneId) -> Vec<String> {
    let places: Vec<&EntrySpot> = (document.entries().spots.get(&id))
        .into_iter()
        .flatten()
        .collect();
    let shares_a_place = |spot: &EntrySpot| {
        (places.iter()).any(|place| {
            place.main_tab == spot.main_tab && place.secondary_tab == spot.secondary_tab
        })
    };
    let mut counted: BTreeMap<String, usize> = BTreeMap::new();
    for entry in placeable::entries(document, library, id) {
        for spot in entry.spots.iter().filter(|spot| shares_a_place(spot)) {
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
