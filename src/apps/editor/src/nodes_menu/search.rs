//! The menu while a search is typed: one ranked list of entries, each listed
//! once however many places it has, those fitting what the menu was opened
//! for first, the others greyed out with why.

use super::{MenuAction, MenuEntry, MenuMemory, MenuView};
use crate::widgets::{Enabled, add_enabled, cached};
use coollab_scenes::{EntrySpot, GroupBox, SecondaryTab};
use scene_format::EntryMetadata;
use std::sync::Arc;
use utils::{ranked_by_similarity, similarity};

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
    let key = (query.clone(), view.entries_key.clone());
    let results = cached(ui.ctx(), egui::Id::new("nodes_menu_search"), key, || {
        Arc::new(ranked_results(&query, entries))
    });
    if results.is_empty() {
        ui.weak("Nothing matches.");
        return None;
    }
    let fitting: Vec<&SearchResult> = results.iter().filter(|result| result.fits).collect();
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
    if enter && let Some(result) = fitting.get(memory.selected) {
        return Some(place(&entries[result.entry]));
    }
    let mut action = None;
    egui::ScrollArea::vertical()
        .id_salt("nodes_menu_search")
        .show(ui, |ui| {
            let mut fitting_index = 0;
            for (index, result) in results.iter().enumerate() {
                let entry = &entries[result.entry];
                if index > 0 && !result.fits && results[index - 1].fits {
                    ui.separator();
                }
                let text = format!("{}    {}", entry.name, result.shown_path);
                let row = match &entry.fit {
                    Ok(_) => {
                        let selected = fitting_index == memory.selected;
                        fitting_index += 1;
                        ui.add(egui::Button::selectable(selected, text))
                    }
                    Err(why) => add_enabled(
                        ui,
                        Enabled::No {
                            why: why.to_string(),
                        },
                        egui::Button::selectable(false, text),
                    ),
                };
                row.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, result.fits, &entry.name)
                });
                if result.fits {
                    view.show_hover(&row, entry, &result.other_paths);
                    if row.clicked() {
                        action = Some(place(entry));
                    }
                }
            }
        });
    action
}

/// One entry a search lists, by its index in the menu's entries.
struct SearchResult {
    entry: usize,
    fits: bool,
    shown_path: String,
    other_paths: Vec<String>,
}

/// The entries matching `query`, best first, those that fit before those
/// that don't: worked out once per query, not per frame.
fn ranked_results(query: &str, entries: &[MenuEntry]) -> Vec<SearchResult> {
    let ranked = ranked_by_similarity(
        query,
        entries.iter().enumerate(),
        |(_, entry)| (entry.search_keys.iter()).map(|(key, weight)| (key.as_str(), *weight)),
        MIN_SIMILARITY,
    );
    let (fitting, greyed): (Vec<_>, Vec<_>) =
        ranked.into_iter().partition(|(_, entry)| entry.fit.is_ok());
    (fitting.into_iter().chain(greyed))
        .map(|(index, entry)| {
            let (shown_path, other_paths) = shown_and_other_paths(query, entry);
            SearchResult {
                entry: index,
                fits: entry.fit.is_ok(),
                shown_path,
                other_paths,
            }
        })
        .collect()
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
    let scores: Vec<f64> = entry.spots.iter().map(score).collect();
    // The first of the best on a tie.
    let best = (scores.iter().enumerate())
        .rev()
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(index, _)| index);
    let mut paths: Vec<String> = entry.spots.iter().map(path_of).collect();
    let Some(best) = best else {
        return (String::new(), paths);
    };
    let shown = paths.remove(best);
    paths.retain(|path| *path != shown);
    paths.dedup();
    (shown, paths)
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
