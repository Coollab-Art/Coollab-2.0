use super::{all_options, label};
use crate::command::commands::debug_options::{ResetAll, Set};
use crate::command::registry::{self, CommandCall, CommandInfo};
use crate::command::{Command, CommandQueue};
use crate::command_button::{command_button, with_chords};
use crate::widgets;
use egui::{Button, Key, PopupCloseBehavior, RichText};
use utils::ranked_by_similarity;
use utils::{DebugOption, DebugOptionKind, DebugOptionValue};

/// View state of the Debug menu: opened and closed by its button, or closed
/// by the popup itself (Escape, a click outside). Not by commands - a client
/// opens it with `window.click`.
#[derive(Default)]
pub struct DebugMenu {
    open: bool,
    query: String,
}

impl DebugMenu {
    /// Draws the Debug menu into `ui`, the right end of the menu bar. Says
    /// how many options are on even while closed, so none stays on unnoticed.
    pub fn show(&mut self, ui: &mut egui::Ui, commands: &mut CommandQueue) {
        let options_on = all_options().filter(|option| option.is_on()).count();
        let title = if options_on == 0 {
            RichText::new("Debug")
        } else {
            RichText::new(format!("Debug ({options_on} on)")).color(ui.visuals().warn_fg_color)
        };
        let Self { open, query } = self;
        let button = ui.button(title);
        if button.clicked() {
            // It opens with an empty search.
            if !*open {
                query.clear();
            }
            *open = !*open;
        }
        egui::Popup::menu(&button)
            .open_bool(open)
            // Stays open while several options are switched in a row.
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| show_entries(ui, query, commands));
    }
}

fn show_entries(ui: &mut egui::Ui, query: &mut String, commands: &mut CommandQueue) {
    let search = widgets::text_field(
        ui,
        egui::TextEdit::singleline(query),
        "Search debug options...",
    );
    search.request_focus();
    // Enter picks the best match, so "type this in the Debug menu" is all a
    // user has to be told. Not with nothing typed: the first row is then just
    // the first alphabetically.
    let enter = !query.trim().is_empty() && ui.input(|input| input.key_pressed(Key::Enter));

    for (rank, entry) in ranked(menu_entries(), query).into_iter().enumerate() {
        let picked_with_enter = enter && rank == 0;
        match entry {
            MenuEntry::Option(option) => match option.kind {
                DebugOptionKind::Choice(choices) => {
                    choice_row(ui, option, choices, picked_with_enter, commands);
                }
                DebugOptionKind::Toggle | DebugOptionKind::Window => {
                    let mut on = option.is_on();
                    let response = ui
                        .checkbox(&mut on, label(option))
                        .on_hover_text(option.description());
                    if response.changed() || picked_with_enter {
                        commands.push(Set {
                            id: option.id.to_owned(),
                            value: DebugOptionValue::Switch(!option.is_on()),
                        });
                    }
                }
            },
            MenuEntry::Button { info, command } => {
                let description = (info.schema)()
                    .as_value()
                    .get("description")
                    .and_then(|description| description.as_str())
                    .unwrap_or_default()
                    .to_owned();
                let button = with_chords(ui, Button::new(command.display_name()), info.id);
                let clicked = ui.add(button).on_hover_text(description).clicked();
                if clicked || picked_with_enter {
                    commands.push_boxed(command);
                }
            }
        }
    }

    ui.separator();
    command_button::<ResetAll>(ui, commands, Button::new("Reset all"));
}

/// A choice's row: its label and a radio button per value. Enter moves it to its next value.
fn choice_row(
    ui: &mut egui::Ui,
    option: &DebugOption,
    choices: &[&str],
    picked_with_enter: bool,
    commands: &mut CommandQueue,
) {
    let current = option.choice();
    let set = |choice: &str| Set {
        id: option.id.to_owned(),
        value: DebugOptionValue::Choice(choice.to_owned()),
    };
    ui.horizontal(|ui| {
        ui.label(label(option)).on_hover_text(option.description());
        for choice in choices {
            if ui.radio(current == Some(*choice), *choice).clicked() && current != Some(*choice) {
                commands.push(set(choice));
            }
        }
    });
    if picked_with_enter {
        let index = (choices.iter()).position(|choice| Some(*choice) == current);
        let next = index.map_or(0, |index| (index + 1) % choices.len());
        if let Some(next) = choices.get(next) {
            commands.push(set(next));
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
    let keys = |entry: &MenuEntry| [(entry.id().to_owned(), 1.0), (entry.display_name(), 1.0)];
    ranked_by_similarity(query, entries, keys, MIN_SIMILARITY)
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
