//! A button or menu item that stands on its own: it issues one command that
//! takes no arguments, named by its type, and shows the chords bound to it.
//! A button that is one row of a list - a switcher card, a palette row - is
//! tied to its item, carries it as an argument and has no chord, so it pushes
//! its command directly instead. See `191-Command Buttons and Key Bindings.md`.

use crate::command::{Command, CommandId, CommandQueue, keymap};
use egui::{Button, Response, Ui};

/// `button` with the command's chords as its shortcut text, issuing the
/// command when clicked.
pub fn command_button<C: Command + CommandId + Default + 'static>(
    ui: &mut Ui,
    commands: &mut CommandQueue,
    button: Button,
) -> Response {
    let response = ui.add(with_chords(ui, button, C::ID));
    if response.clicked() {
        commands.push(C::default());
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
