//! A button or menu item that issues one command and is greyed, with why on
//! hover, while the command can't run. One that stands on its own issues a
//! command that takes no arguments, named by its type, and shows the chords
//! bound to it (`command_button`), an icon's on hover (`command_icon_button`). One tied to its item - an input of the
//! Inspector - carries the item as the command's arguments and has no chord
//! (`command_button_with`); a list judging its rows itself, the palette,
//! pushes its command directly. See `191-Command Buttons and Key Bindings.md`.

use crate::command::{Availability, Command, CommandId, CommandQueue, keymap};
use crate::widgets::{self, Enabled};
use egui::{Button, Response, Role, Ui, WidgetInfo};
use std::hash::Hash;

/// `button` with the command's chords as its shortcut text, issuing the
/// command when clicked. Greyed, with why on hover, while the command can't
/// run - as the palette greys its row. Availability is judged once the
/// frame's commands have run, so it lags by a frame.
pub fn command_button<C: Command + CommandId + Default + 'static>(
    ui: &mut Ui,
    commands: &mut CommandQueue,
    button: Button,
) -> Response {
    let enabled = enabled(commands.shown::<C>());
    let response = widgets::add_enabled(ui, enabled, with_chords(ui, button, C::ID));
    if response.clicked() {
        commands.push(C::default());
    }
    response
}

/// [`command_button`] for an icon button, beside which its chords would be wider than it:
/// `action`, and its chords, on hover. A screen reader names it `action`, not its icon.
pub fn command_icon_button<C: Command + CommandId + Default + 'static>(
    ui: &mut Ui,
    commands: &mut CommandQueue,
    button: Button,
    action: &str,
) -> Response {
    let enabled = enabled(commands.shown::<C>());
    let response = widgets::add_enabled(ui, enabled, button);
    let is_enabled = response.enabled();
    response.widget_info(|| WidgetInfo::labeled(Role::Button, is_enabled, action));
    let response = response.on_hover_ui(|ui| {
        ui.label(with_chords_text(ui.ctx(), action, C::ID));
    });
    if response.clicked() {
        commands.push(C::default());
    }
    response
}

/// `text`, then the chords bound to `command_id` in brackets, when it has some: "Pause (Space)".
pub fn with_chords_text(ctx: &egui::Context, text: &str, command_id: &str) -> String {
    match keymap::chords_label(ctx, command_id) {
        Some(chords) => format!("{text} ({chords})"),
        None => text.to_owned(),
    }
}

/// `button` issuing `command`, which takes arguments, greyed as
/// [`command_button`] greys it.
pub fn command_button_with<C: Command + CommandId + Hash + Clone + 'static>(
    ui: &mut Ui,
    commands: &mut CommandQueue,
    button: Button,
    command: C,
) -> Response {
    let enabled = enabled(commands.shown_with(command.clone()));
    let response = widgets::add_enabled(ui, enabled, button);
    if response.clicked() {
        commands.push(command);
    }
    response
}

/// `button` with the chords bound to `command_id` as its shortcut text, for
/// a button that knows its command by id only.
pub fn with_chords<'a>(ui: &Ui, button: Button<'a>, command_id: &str) -> Button<'a> {
    match keymap::chords_label(ui.ctx(), command_id) {
        Some(chords) => button.shortcut_text(chords),
        None => button,
    }
}

fn enabled(availability: Option<&Availability>) -> Enabled {
    match availability {
        Some(Availability::Unavailable { reason, .. }) => Enabled::No {
            why: reason.clone(),
        },
        Some(Availability::Available) | None => Enabled::Yes,
    }
}
