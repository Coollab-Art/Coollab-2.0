//! Who else has the open project open: the persons of its other live
//! sessions, from their heartbeats - which a sync client carries with a delay,
//! so on Google Drive it can be a minute or two late either way.

use crate::document::Document;
use crate::project::Session;

/// The other live sessions, each as the person it is and how long ago it last
/// said it is here, in seconds.
pub fn live_persons(session: &Session, document: &Document) -> Vec<(String, u64)> {
    session
        .others_here(utils::now_unix_seconds())
        .map(|(other, ago)| (document.person_name(other), ago.as_secs()))
        .collect()
}

/// In the menu bar: who else is here, if anyone, with when each was last seen
/// on hover.
pub fn show_whos_here(ui: &mut egui::Ui, session: &Session, document: &Document) {
    let names = session.here();
    if names.is_empty() {
        return;
    }
    let names_list = names
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    ui.label(format!("👥 {names_list}")).on_hover_ui(|ui| {
        ui.label("Also in this project:");
        for (name, ago) in live_persons(session, document) {
            ui.label(format!("{name}: seen {ago} s ago"));
        }
    });
}
