use crate::document::{Document, Origin};
use egui_extras::{Column, TableBuilder};

/// The project's entries no list shows: the copies of library entries its UiNodes run, the
/// default functions their unwired inputs place among them, each with where it comes from.
pub fn show_hidden_entries(ui: &mut egui::Ui, document: &Document) {
    let hidden: Vec<_> = (document.copies_and_tables())
        .filter(|(_, entry)| !entry.is_listed_in_project())
        .collect();
    if hidden.is_empty() {
        ui.label("The project holds no hidden entry.");
        return;
    }
    let scenes = document.compilable_scenes();
    TableBuilder::new(ui)
        .striped(true)
        .column(Column::auto())
        .column(Column::auto().resizable(true))
        .column(Column::auto().resizable(true))
        .column(Column::remainder().clip(true))
        .header(20.0, |mut header| {
            for title in ["Id", "Name", "From", "Default function of"] {
                header.col(|ui| {
                    ui.strong(title);
                });
            }
        })
        .body(|body| {
            body.rows(18.0, hidden.len(), |mut row| {
                let (id, entry) = hidden[row.index()];
                let library_entry = entry.origin().and_then(Origin::entry);
                row.col(|ui| {
                    ui.label(id.to_string());
                });
                row.col(|ui| {
                    ui.label(entry.name());
                });
                row.col(|ui| {
                    ui.label(match entry.origin() {
                        Some(Origin::Library {
                            entry,
                            version_hash,
                        }) => format!("the library's {entry}, version {version_hash:016x}"),
                        Some(Origin::File { path, version_hash }) => {
                            format!("{}, version {version_hash:016x}", path.display())
                        }
                        None => "-".to_owned(),
                    });
                });
                row.col(|ui| {
                    let path = library_entry.and_then(|entry| entry.library_path());
                    let resolves = path.filter(|path| scenes.default_function(path) == Some(id));
                    ui.label(resolves.unwrap_or("-"));
                });
            });
        });
}
