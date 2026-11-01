//! Who else has the open project open: the persons of its other live
//! sessions, from their heartbeats - which a sync client carries with a delay,
//! so on Drive it can be a minute or two late either way.

use crate::document::Document;
use crate::project::{Project, now_unix_seconds};

/// The other live sessions, each as the person it is and how long ago it last
/// said it is here, in seconds.
pub fn live_persons<'a>(project: &'a Project, document: &'a Document) -> Vec<(String, u64)> {
    project
        .live_sessions(now_unix_seconds())
        .into_iter()
        .map(|(session, ago)| {
            let name = document
                .person(session)
                .map_or_else(|| "Someone".to_owned(), |person| person.name.clone());
            (name, ago)
        })
        .collect()
}

/// In the menu bar: who else is here, if anyone, with when each was last seen
/// on hover.
pub fn show_whos_here(ui: &mut egui::Ui, project: &Project, document: &Document) {
    let persons = live_persons(project, document);
    if persons.is_empty() {
        return;
    }
    let mut names: Vec<&str> = persons.iter().map(|(name, _)| name.as_str()).collect();
    names.dedup();
    let details = persons
        .iter()
        .map(|(name, ago)| format!("{name}: seen {ago} s ago"))
        .collect::<Vec<_>>()
        .join("\n");
    ui.label(format!("👥 {}", names.join(", ")))
        .on_hover_text(format!("Also in this project:\n{details}"));
}
