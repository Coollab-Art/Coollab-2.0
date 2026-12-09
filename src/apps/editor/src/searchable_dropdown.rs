//! A dropdown whose list a field filters as one types: each entry its thumbnail beside its name,
//! sorted by name, one that may not be chosen greyed with why. The arrow keys move a highlight
//! over the entries that may be chosen, Enter picks it, as in the nodes menu's search.

use crate::command::keymap::Chord;
use crate::nodes_menu::paint_thumbnail;
use crate::widgets::{self, Enabled};
use egui::{Id, Key, Modifiers, PopupCloseBehavior, TextEdit, Ui};
use egui_phosphor::regular as icons;

/// One entry of a [`searchable_dropdown`].
pub struct DropdownEntry {
    pub name: String,
    pub is_selected: bool,
    /// Why it may not be chosen; `None` when it may.
    pub refused: Option<String>,
}

const THUMBNAIL_SIZE: f32 = 20.0;
/// How tall the list is once it holds more than fits.
const LIST_HEIGHT: f32 = 300.0;

/// What the open dropdown remembers between frames.
#[derive(Clone, Default)]
struct Search {
    filter: String,
    /// Among the entries shown that may be chosen, the one Enter picks: the first again as the
    /// filter changes.
    highlighted: usize,
}

/// The dropdown `id`, showing `selected` while closed, listing the entries `entries` gives -
/// asked only while it is open, sorted by name - whose name holds what is typed in its field, or
/// `empty` when none does: the index in `entries` of the one picked.
pub fn searchable_dropdown(
    ui: &mut Ui,
    id: Id,
    selected: &str,
    empty: &str,
    entries: impl FnOnce() -> Vec<DropdownEntry>,
) -> Option<usize> {
    let search_id = id.with("search");
    let popup_id = id.with("popup");
    let button = egui::Button::new(selected)
        .right_text(icons::CARET_DOWN)
        .min_size(egui::vec2(ui.spacing().combo_width, 0.0));
    let button = ui.add(button);
    ui.ctx().accesskit_node_builder(button.id, |node| {
        node.set_role(egui::accesskit::Role::ComboBox);
    });
    let mut picked = None;
    let shown = egui::Popup::menu(&button)
        .id(popup_id)
        .width(button.rect.width())
        // Clicking its own field keeps it open.
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(ui.available_width());
            let mut search: Search = ui.data(|data| data.get_temp(search_id)).unwrap_or_default();
            // Before the field, which would take them.
            let [down, up, enter] = [Key::ArrowDown, Key::ArrowUp, Key::Enter]
                .map(|key| Chord::logical(Modifiers::NONE, key).consume(ui));
            let field = widgets::text_field(ui, TextEdit::singleline(&mut search.filter), "Search");
            if !field.has_focus() {
                field.request_focus();
            }
            if field.changed() {
                search.highlighted = 0;
            }
            let needle = search.filter.to_lowercase();
            let shown: Vec<(usize, DropdownEntry)> = (entries().into_iter().enumerate())
                .filter(|(_, entry)| entry.name.to_lowercase().contains(&needle))
                .collect();
            let choosable: Vec<usize> = (shown.iter().enumerate())
                .filter(|(_, (_, entry))| entry.refused.is_none())
                .map(|(position, _)| position)
                .collect();
            let last = choosable.len().saturating_sub(1);
            if down {
                search.highlighted += 1;
            }
            if up {
                search.highlighted = search.highlighted.saturating_sub(1);
            }
            search.highlighted = search.highlighted.min(last);
            let highlighted = choosable.get(search.highlighted).copied();
            if enter && let Some(position) = highlighted {
                picked = Some(shown[position].0);
            }
            if shown.is_empty() {
                ui.weak(empty);
            }
            // At least its full height while it scrolls: sized by what the popup was last frame,
            // it would keep the height of a search that matched almost nothing.
            egui::ScrollArea::vertical()
                .max_height(LIST_HEIGHT)
                .min_scrolled_height(LIST_HEIGHT)
                .show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    for (position, (index, entry)) in shown.into_iter().enumerate() {
                        let background = ui.painter().add(egui::Shape::Noop);
                        let enabled = match entry.refused {
                            None => Enabled::Yes,
                            Some(why) => Enabled::No { why },
                        };
                        let row = ui.horizontal(|ui| {
                            let (rect, _) = ui.allocate_exact_size(
                                egui::Vec2::splat(THUMBNAIL_SIZE),
                                egui::Sense::hover(),
                            );
                            paint_thumbnail(ui, rect, &entry.name);
                            let label = egui::Button::selectable(entry.is_selected, &entry.name)
                                .frame(false);
                            widgets::add_enabled(ui, enabled, label)
                        });
                        if highlighted == Some(position) {
                            let visuals = &ui.visuals().widgets.hovered;
                            ui.painter().set(
                                background,
                                egui::Shape::rect_filled(
                                    row.response.rect,
                                    visuals.corner_radius,
                                    visuals.weak_bg_fill,
                                ),
                            );
                            if down || up {
                                row.response.scroll_to_me(None);
                            }
                        }
                        if row.inner.clicked() {
                            picked = Some(index);
                        }
                    }
                });
            ui.data_mut(|data| data.insert_temp(search_id, search));
        });
    if picked.is_some() {
        egui::Popup::close_id(ui.ctx(), popup_id);
    }
    // Closed, it opens on the whole list again.
    if shown.is_none() || picked.is_some() {
        ui.data_mut(|data| data.remove::<Search>(search_id));
    }
    picked
}
