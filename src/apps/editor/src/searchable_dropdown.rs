//! A dropdown whose list a field filters as one types: each entry its thumbnail beside its name,
//! sorted by name, one that may not be chosen greyed with why.

use crate::nodes_menu::paint_thumbnail;
use crate::widgets::{self, Enabled};
use egui::{Id, TextEdit, Ui};

/// One entry of a [`searchable_dropdown`].
pub struct DropdownEntry {
    pub name: String,
    pub is_selected: bool,
    /// Why it may not be chosen; `None` when it may.
    pub refused: Option<String>,
}

const THUMBNAIL_SIZE: f32 = 20.0;

/// The dropdown `id`, showing `selected` while closed, listing the entries `entries` gives -
/// asked only while it is open, sorted by name - whose name holds what is typed in its field, or
/// `empty` when none does: the index in `entries` of the one clicked.
pub fn searchable_dropdown(
    ui: &mut Ui,
    id: Id,
    selected: &str,
    empty: &str,
    entries: impl FnOnce() -> Vec<DropdownEntry>,
) -> Option<usize> {
    let filter_id = id.with("filter");
    let mut clicked = None;
    let shown = egui::ComboBox::from_id_salt(id)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            let mut filter: String = ui.data(|data| data.get_temp(filter_id)).unwrap_or_default();
            let field = widgets::text_field(ui, TextEdit::singleline(&mut filter), "Search");
            if !field.has_focus() {
                field.request_focus();
            }
            let needle = filter.to_lowercase();
            let mut is_empty = true;
            let shown = (entries().into_iter().enumerate())
                .filter(|(_, entry)| entry.name.to_lowercase().contains(&needle));
            for (index, entry) in shown {
                is_empty = false;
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
                    let label =
                        egui::Button::selectable(entry.is_selected, &entry.name).frame(false);
                    widgets::add_enabled(ui, enabled, label)
                });
                if row.inner.clicked() {
                    clicked = Some(index);
                }
            }
            if is_empty {
                ui.weak(empty);
            }
            ui.data_mut(|data| data.insert_temp(filter_id, filter));
        });
    // Closed, it opens on the whole list again.
    if shown.inner.is_none() {
        ui.data_mut(|data| data.remove::<String>(filter_id));
    }
    clicked
}
