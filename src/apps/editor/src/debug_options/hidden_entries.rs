use crate::document::{Document, Origin, SceneId};
use egui_extras::{Column, TableBuilder};
use std::collections::{BTreeMap, BTreeSet};

/// The project's entries no list shows: the copies of library entries its UiNodes run, the
/// default functions their unwired inputs place and the modules their code imports among them,
/// each with where it comes from and the copies depending on it.
pub fn show_hidden_entries(ui: &mut egui::Ui, document: &Document) {
    let hidden: Vec<_> = (document.copies_and_tables())
        .filter(|(_, entry)| !entry.is_listed_in_project())
        .collect();
    if hidden.is_empty() {
        ui.label("The project holds no hidden entry.");
        return;
    }
    let mut dependents: BTreeMap<SceneId, Vec<&str>> = BTreeMap::new();
    for (_, entry) in document.copies_and_tables() {
        // A copy naming one twice, as a default and a module, is listed once.
        let depended_on: BTreeSet<SceneId> = entry.dependencies().ids().collect();
        for dependency in depended_on {
            dependents.entry(dependency).or_default().push(entry.name());
        }
    }
    TableBuilder::new(ui)
        .striped(true)
        .column(Column::auto())
        .column(Column::auto().resizable(true))
        .column(Column::auto().resizable(true))
        .column(Column::remainder().clip(true))
        .header(20.0, |mut header| {
            for title in ["Id", "Name", "From", "Depended on by"] {
                header.col(|ui| {
                    ui.strong(title);
                });
            }
        })
        .body(|body| {
            body.rows(18.0, hidden.len(), |mut row| {
                let (id, entry) = hidden[row.index()];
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
                        Some(Origin::File {
                            path, version_hash, ..
                        }) => {
                            format!("{}, version {version_hash:016x}", path.display())
                        }
                        None => "-".to_owned(),
                    });
                });
                row.col(|ui| {
                    let names = dependents.get(&id).map(|names| names.join(", "));
                    ui.label(names.unwrap_or_else(|| "-".to_owned()));
                });
            });
        });
}
