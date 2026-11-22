//! The menu while a search is typed: one ranked list of entries, each listed
//! once however many places it has, those fitting what the menu was opened
//! for first, the others greyed out with why.

use super::{MenuAction, MenuEntry, MenuMemory, MenuView};
use crate::widgets::{Enabled, add_enabled};
use coollab_scenes::{EntrySpot, GroupBox, SecondaryTab};
use scene_format::EntryMetadata;
use utils::{Error, ranked_by_similarity, similarity};

const NAME_WEIGHT: f64 = 1.0;
/// Slightly less than the name, so an exact name wins a tie.
const KEYWORD_WEIGHT: f64 = 0.9;
/// A tab's or a category's name, and a secondary tab's synonyms.
const SPOT_WEIGHT: f64 = 0.6;
/// The weighted similarity below which an entry is not listed.
const MIN_SIMILARITY: f64 = 0.5;

/// The ranked list for `memory`'s query: Enter places the selected fitting
/// result, the arrows move the selection over the fitting ones only.
pub(super) fn show_search_results(
    ui: &mut egui::Ui,
    view: &MenuView,
    entries: &[MenuEntry],
    memory: &mut MenuMemory,
) -> Option<MenuAction> {
    let query = memory.query.trim().to_owned();
    if memory.selected_for != query {
        memory.selected = 0;
        memory.selected_for.clone_from(&query);
    }
    let ranked = ranked_by_similarity(
        &query,
        entries.iter(),
        |entry| {
            (entry.search_keys.iter())
                .map(|(key, weight)| (key.as_str(), *weight))
                .collect()
        },
        MIN_SIMILARITY,
    );
    let mut fitting: Vec<&MenuEntry> = Vec::new();
    let mut greyed: Vec<(&MenuEntry, &Error)> = Vec::new();
    for entry in ranked {
        match &entry.fit {
            Ok(_) => fitting.push(entry),
            Err(why) => greyed.push((entry, why)),
        }
    }
    if fitting.is_empty() && greyed.is_empty() {
        ui.weak("Nothing matches.");
        return None;
    }
    let (down, up, enter) = ui.input_mut(|input| {
        (
            input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            input.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
        )
    });
    let last = fitting.len().saturating_sub(1);
    if down {
        memory.selected = (memory.selected + 1).min(last);
    }
    if up {
        memory.selected = memory.selected.saturating_sub(1);
    }
    memory.selected = memory.selected.min(last);
    if enter && let Some(entry) = fitting.get(memory.selected) {
        return Some(place(entry));
    }
    let mut action = None;
    egui::ScrollArea::vertical()
        .id_salt("nodes_menu_search")
        .show(ui, |ui| {
            for (index, entry) in fitting.iter().enumerate() {
                let (path, others) = shown_and_other_paths(&query, entry);
                let text = format!("{}    {path}", entry.name);
                let row = ui.add(egui::Button::selectable(index == memory.selected, text));
                row.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &entry.name)
                });
                view.show_hover(&row, entry, Some(&others));
                if row.clicked() {
                    action = Some(place(entry));
                }
            }
            if !fitting.is_empty() && !greyed.is_empty() {
                ui.separator();
            }
            for (entry, why) in greyed {
                let (path, _) = shown_and_other_paths(&query, entry);
                let text = format!("{}    {path}", entry.name);
                let row = add_enabled(
                    ui,
                    Enabled::No {
                        why: why.to_string(),
                    },
                    egui::Button::selectable(false, text),
                );
                row.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, false, &entry.name)
                });
            }
        });
    action
}

fn place(entry: &MenuEntry) -> MenuAction {
    MenuAction::Place {
        placing: entry.placing.clone(),
        input: None,
    }
}

/// What a search finds an entry by, each with its weight: its name, its
/// keywords, and the names of its spots.
pub(super) fn search_keys(
    name: &str,
    metadata: &EntryMetadata,
    spots: &[EntrySpot],
) -> Vec<(String, f64)> {
    let mut keys = vec![(name.to_owned(), NAME_WEIGHT)];
    keys.extend((metadata.keywords.iter()).map(|keyword| (keyword.clone(), KEYWORD_WEIGHT)));
    for spot in spots {
        keys.extend(spot_names(spot).into_iter().map(|name| (name, SPOT_WEIGHT)));
    }
    keys
}

/// The names of `spot`'s tabs and category, and its secondary tab's
/// synonyms: what a search may name the spot by.
fn spot_names(spot: &EntrySpot) -> Vec<String> {
    let mut names = vec![spot.main_tab.label().to_owned()];
    if let Some(secondary) = spot.secondary_tab {
        names.push(secondary.label().to_owned());
        names.extend(
            synonyms(secondary)
                .iter()
                .map(|synonym| (*synonym).to_owned()),
        );
    }
    if let Some(GroupBox::Category(category)) = &spot.group_box {
        names.push(category.clone());
    }
    names
}

/// Other words a user would search a secondary tab by.
fn synonyms(secondary: SecondaryTab) -> &'static [&'static str] {
    match secondary {
        SecondaryTab::Modifiers => &["effect", "filter", "post-process"],
        SecondaryTab::Blends => &["blend mode"],
        SecondaryTab::Generators
        | SecondaryTab::Renderers
        | SecondaryTab::Transitions
        | SecondaryTab::Analyzers
        | SecondaryTab::Other => &[],
    }
}

/// The path `entry` is shown with - the spot whose name `query` matches
/// best, else its first - and its other paths.
fn shown_and_other_paths(query: &str, entry: &MenuEntry) -> (String, Vec<String>) {
    let score = |spot: &EntrySpot| {
        (spot_names(spot).iter())
            .map(|name| similarity(query, name))
            .fold(0.0, f64::max)
    };
    let best = (entry.spots.iter().enumerate())
        .max_by(|(a_index, a), (b_index, b)| {
            score(a).total_cmp(&score(b)).then(b_index.cmp(a_index))
        })
        .map(|(index, _)| index);
    let mut all: Vec<String> = entry.spots.iter().map(path_of).collect();
    all.dedup();
    match best {
        Some(best) => {
            let shown = path_of(&entry.spots[best]);
            all.retain(|path| *path != shown);
            (shown, all)
        }
        None => (String::new(), all),
    }
}

/// "Images > Modifiers > Glitch".
fn path_of(spot: &EntrySpot) -> String {
    let mut parts = vec![spot.main_tab.label().to_owned()];
    parts.extend(
        spot.secondary_tab
            .map(|secondary| secondary.label().to_owned()),
    );
    parts.extend(
        spot.group_box
            .as_ref()
            .map(|group_box| group_box.label().to_owned()),
    );
    parts.join(" > ")
}
