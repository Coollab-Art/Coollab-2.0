use super::{all_options, label};
use crate::command::commands::{debug_menu, debug_options::Set};
use crate::command::registry::{self, CommandCall, CommandInfo};
use crate::command::{Command, CommandQueue};
use egui::{Align, Key, Layout, PopupCloseBehavior, RichText};
use utils::DebugOption;

/// View state of the Debug menu. Opened by `commands::debug_menu::Open`,
/// closed by `commands::debug_menu::Close` or by the popup itself (Escape, a
/// click outside).
#[derive(Default)]
pub struct DebugMenu {
    open: bool,
    query: String,
}

impl DebugMenu {
    /// Opens it with an empty search. Already open, it keeps what was typed.
    pub fn open(&mut self) {
        if !self.open {
            self.query.clear();
        }
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Draws the Debug menu at the right end of the menu bar `ui` is. Says
    /// how many options are on even while closed, so none stays on unnoticed.
    pub fn show(&mut self, ui: &mut egui::Ui, commands: &mut CommandQueue) {
        let options_on = all_options().filter(|option| option.is_on()).count();
        let title = if options_on == 0 {
            RichText::new("Debug")
        } else {
            RichText::new(format!("Debug ({options_on} on)")).color(ui.visuals().warn_fg_color)
        };
        let Self { open, query } = self;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let button = ui.button(title);
            if button.clicked() {
                if *open {
                    commands.push(debug_menu::Close);
                } else {
                    commands.push(debug_menu::Open);
                }
            }
            egui::Popup::menu(&button)
                .open_bool(open)
                // Stays open while several options are switched in a row.
                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| show_entries(ui, query, commands));
        });
    }
}

fn show_entries(ui: &mut egui::Ui, query: &mut String, commands: &mut CommandQueue) {
    let search = ui.add(egui::TextEdit::singleline(query).hint_text("Search debug options..."));
    search.request_focus();
    // Enter picks the best match, so "type this in the Debug menu" is all a
    // user has to be told. Not with nothing typed: the first row is then just
    // the first alphabetically.
    let enter = !query.trim().is_empty() && ui.input(|input| input.key_pressed(Key::Enter));

    for (rank, entry) in ranked(menu_entries(), query).into_iter().enumerate() {
        let picked_with_enter = enter && rank == 0;
        match entry {
            MenuEntry::Option(option) => {
                let mut on = option.is_on();
                let response = ui
                    .checkbox(&mut on, label(option))
                    .on_hover_text(option.description());
                if response.changed() || picked_with_enter {
                    commands.push(Set {
                        id: option.id.to_owned(),
                        value: !option.is_on(),
                    });
                }
            }
            MenuEntry::Button { info, command } => {
                let description = (info.schema)()
                    .as_value()
                    .get("description")
                    .and_then(|description| description.as_str())
                    .unwrap_or_default()
                    .to_owned();
                let clicked = ui
                    .button(command.display_name())
                    .on_hover_text(description)
                    .clicked();
                if clicked || picked_with_enter {
                    commands.push_boxed(command);
                }
            }
        }
    }

    ui.separator();
    if ui.button("Reset all").clicked() {
        for option in all_options().filter(|option| option.is_on()) {
            commands.push(Set {
                id: option.id.to_owned(),
                value: false,
            });
        }
    }
}

/// One row of the Debug menu.
enum MenuEntry {
    Option(&'static DebugOption),
    Button {
        info: &'static CommandInfo,
        command: Box<dyn Command>,
    },
}

impl MenuEntry {
    fn id(&self) -> &'static str {
        match self {
            MenuEntry::Option(option) => option.id,
            MenuEntry::Button { info, .. } => info.id,
        }
    }

    fn display_name(&self) -> String {
        match self {
            MenuEntry::Option(option) => label(option),
            MenuEntry::Button { command, .. } => command.display_name(),
        }
    }
}

/// The options and the debug buttons, sorted by id: the dotted prefixes group
/// them, so nobody has to choose an order.
fn menu_entries() -> Vec<MenuEntry> {
    let options = all_options().map(MenuEntry::Option);
    let buttons = registry::REGISTRY
        .iter()
        .filter(|info| info.is_debug_button)
        .filter_map(|info| {
            // A debug button always parses without arguments - the registry
            // tests hold every one to it.
            let command = registry::parse(CommandCall {
                id: info.id.to_owned(),
                args: None,
            })
            .ok()?;
            Some(MenuEntry::Button { info, command })
        });
    let mut entries: Vec<MenuEntry> = options.chain(buttons).collect();
    entries.sort_by_key(MenuEntry::id);
    entries
}

/// The rows to show, best first: all of them by id with no query, the ones
/// resembling it best-first with one.
fn ranked(entries: Vec<MenuEntry>, query: &str) -> Vec<MenuEntry> {
    const MIN_SIMILARITY: f64 = 0.7;

    let query = query.trim();
    if query.is_empty() {
        return entries;
    }
    let mut scored: Vec<(f64, MenuEntry)> = entries
        .into_iter()
        .map(|entry| {
            let similarity = utils::similarity(query, entry.id())
                .max(utils::similarity(query, &entry.display_name()));
            (similarity, entry)
        })
        .filter(|(similarity, _)| *similarity >= MIN_SIMILARITY)
        .collect();
    // Stable, so equally close rows stay in id order.
    scored.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    scored.into_iter().map(|(_, entry)| entry).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ids are what options are saved and set by, and a button shares the
    /// menu with them.
    #[test]
    fn ids_are_unique_and_every_option_documents_itself() {
        let mut ids: Vec<&str> = menu_entries().iter().map(MenuEntry::id).collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count);
        for option in all_options() {
            assert!(
                !option.description().is_empty(),
                "`{}` has no doc comment",
                option.id
            );
        }
    }
}
