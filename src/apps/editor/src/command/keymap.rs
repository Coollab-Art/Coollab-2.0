//! Keyboard shortcuts, as commands. A chord names a command; pressing it
//! issues one, the same way a button or a gesture does. Only commands that
//! take no arguments can be bound - a chord has none to give - and a binding
//! names its command by type, so the label a button shows for it
//! ([`chords_label`]) and the command a press builds cannot disagree
//! (`191-Command Buttons and Key Bindings.md`).
//!
//! A chord says whether it means a *character* or a *key position*. `Ctrl+S`
//! is meaningful as a character and should stay `Ctrl+S` on every layout;
//! `WASD` is meaningful as a square under the left hand and should stay one
//! on AZERTY, where the letters differ. The choice belongs to the binding,
//! not the command: a command has no intrinsic preference.

use super::{Availability, Command, CommandId, CommandQueue, commands};
use egui::{Key, Modifiers};
use egui_noodle::keyboard_is_free;

/// One key combination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub modifiers: Modifiers,
    pub key: KeySpec,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySpec {
    /// What the key *means* in the user's layout.
    Logical(Key),
    /// Where the key *is*. Falls back to the logical key on platforms that
    /// report no physical key (notably the web), rather than never firing.
    // TODO(Editor) no default binding is positional yet; the camera's WASD
    // will be the first.
    #[expect(dead_code, reason = "no binding is positional yet, see the TODO above")]
    Physical(Key),
}

impl Chord {
    pub const fn logical(modifiers: Modifiers, key: Key) -> Self {
        Self {
            modifiers,
            key: KeySpec::Logical(key),
        }
    }

    /// Whether the chord was pressed this frame, consuming the press so no
    /// other widget acts on it. Repeats count, so a held key fires every
    /// repeat - what a nudge wants. The modifiers must match exactly, not as
    /// egui's `consume_key` matches them, ignoring Shift and Alt: Ctrl+Shift+Z
    /// would undo.
    pub fn consume(self, ui: &egui::Ui) -> bool {
        ui.input_mut(|input| {
            let pressed = input.events.iter().position(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        physical_key,
                        key: logical,
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.matches_exact(self.modifiers) && match self.key {
                        KeySpec::Logical(key) => *logical == key,
                        KeySpec::Physical(key) => physical_key.unwrap_or(*logical) == key,
                    }
                )
            });
            if let Some(index) = pressed {
                input.events.remove(index);
            }
            pressed.is_some()
        })
    }

    /// Whether the chord's key was released this frame - the edit-done signal
    /// for a held key.
    pub fn released(self, ui: &egui::Ui) -> bool {
        ui.input(|input| input.key_released(self.key()))
    }

    /// How a menu item or a button shows it: "Ctrl+Z", or "Cmd+Z" on macOS.
    // TODO(Editor) a positional chord should read as the key at that position
    // in the user's layout - physical `W` is "Z" on AZERTY.
    pub fn label(self, ctx: &egui::Context) -> String {
        ctx.format_shortcut(&egui::KeyboardShortcut::new(self.modifiers, self.key()))
    }

    fn key(self) -> Key {
        match self.key {
            KeySpec::Logical(key) | KeySpec::Physical(key) => key,
        }
    }
}

/// Redo has two popular chords; both are honoured, and both are shown, Ctrl+Y
/// first because it is the primary one on Windows and Linux. macOS expects
/// Cmd+Shift+Z first, so the order will want to be per platform.
const UNDO: Chord = Chord::logical(Modifiers::COMMAND, Key::Z);
const REDO: [Chord; 2] = [
    Chord::logical(Modifiers::COMMAND, Key::Y),
    Chord::logical(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z),
];
const PALETTE: Chord = Chord::logical(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::P);
const EXPORT_IMAGE: Chord = Chord::logical(Modifiers::COMMAND, Key::E);
const ADD_NODE: Chord = Chord::logical(Modifiers::NONE, Key::A);
const DUPLICATE: Chord = Chord::logical(Modifiers::COMMAND, Key::D);
const PLAY_OR_PAUSE: Chord = Chord::logical(Modifiers::NONE, Key::Space);
const STOP_LEARNING: Chord = Chord::logical(Modifiers::NONE, Key::Escape);

const BINDINGS: &[Binding] = &[
    Binding::new::<commands::history::Undo>(&[UNDO], WhileTyping::Yields),
    Binding::new::<commands::history::Redo>(&REDO, WhileTyping::Yields),
    // How the palette is reached, so it works from anywhere.
    Binding::new::<commands::palette::Open>(&[PALETTE], WhileTyping::Fires),
    Binding::new::<commands::image_export_dialog::Open>(&[EXPORT_IMAGE], WhileTyping::Yields),
    Binding::new::<commands::nodes_menu::Open>(&[ADD_NODE], WhileTyping::Yields),
    Binding::new::<commands::graph::Duplicate>(&[DUPLICATE], WhileTyping::Yields),
    // Each available only while it changes something, so Space does what the button shows.
    Binding::while_available::<commands::preview::Play>(&[PLAY_OR_PAUSE], WhileTyping::Yields),
    Binding::while_available::<commands::preview::Pause>(&[PLAY_OR_PAUSE], WhileTyping::Yields),
    // Escape is everyone's: taken only while a control is being learned.
    Binding::while_available::<commands::controllers::StopLearning>(
        &[STOP_LEARNING],
        WhileTyping::Yields,
    ),
];

/// Chords bound to one command, primary first.
struct Binding {
    chords: &'static [Chord],
    command_id: &'static str,
    build: fn() -> Box<dyn Command>,
    while_typing: WhileTyping,
    /// Whether its chords are its own only while its command can run, as the last judging
    /// found: `None` for a binding they always are.
    available: Option<fn(&mut CommandQueue) -> bool>,
}

/// What a binding does while a text field or a modal dialog has the
/// keyboard ([`keyboard_is_free`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum WhileTyping {
    /// Leaves the key to the field or the dialog: Ctrl+Z in a field is the
    /// field's, and A must not open the nodes menu behind the export dialog.
    Yields,
    Fires,
}

impl Binding {
    const fn new<C: Command + CommandId + Default + 'static>(
        chords: &'static [Chord],
        while_typing: WhileTyping,
    ) -> Self {
        Self {
            chords,
            command_id: C::ID,
            build: build::<C>,
            while_typing,
            available: None,
        }
    }

    /// [`Self::new`], its chords left to others while `C` cannot run.
    const fn while_available<C: Command + CommandId + Default + 'static>(
        chords: &'static [Chord],
        while_typing: WhileTyping,
    ) -> Self {
        Self {
            available: Some(is_available::<C>),
            ..Self::new::<C>(chords, while_typing)
        }
    }
}

fn build<C: Command + Default + 'static>() -> Box<dyn Command> {
    Box::new(C::default())
}

fn is_available<C: Command + CommandId + Default + 'static>(commands: &mut CommandQueue) -> bool {
    matches!(commands.shown::<C>(), Some(Availability::Available))
}

/// Reads this frame's keys and issues the commands they are bound to.
pub fn issue_shortcut_commands(ui: &egui::Ui, commands: &mut CommandQueue) {
    let keyboard_is_free = keyboard_is_free(ui.ctx());
    for binding in BINDINGS {
        if !keyboard_is_free && binding.while_typing == WhileTyping::Yields {
            continue;
        }
        if binding
            .available
            .is_some_and(|available| !available(commands))
        {
            continue;
        }
        if binding.chords.iter().any(|chord| chord.consume(ui)) {
            commands.push_boxed((binding.build)());
        }
    }
}

/// Every chord bound to the command, as a button shows them - "Ctrl+Y /
/// Ctrl+Shift+Z". `None` when it has none.
pub fn chords_label(ctx: &egui::Context, command_id: &str) -> Option<String> {
    let binding = BINDINGS
        .iter()
        .find(|binding| binding.command_id == command_id)?;
    let labels: Vec<String> = binding
        .chords
        .iter()
        .map(|chord| chord.label(ctx))
        .collect();
    Some(labels.join(" / "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second binding for the same command would never be shown, and one
    /// chord bound twice would issue both commands - unless each binding takes
    /// it only while its command can run, as Play and Pause share Space.
    #[test]
    fn no_command_and_no_chord_is_bound_twice() {
        let mut ids: Vec<&str> = BINDINGS.iter().map(|binding| binding.command_id).collect();
        let binding_count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), binding_count);

        let chords: Vec<(Chord, bool)> = BINDINGS
            .iter()
            .flat_map(|binding| {
                let conditional = binding.available.is_some();
                binding
                    .chords
                    .iter()
                    .map(move |chord| (*chord, conditional))
            })
            .collect();
        for (index, (chord, conditional)) in chords.iter().enumerate() {
            for (other, other_conditional) in &chords[index + 1..] {
                assert!(
                    other != chord || (*conditional && *other_conditional),
                    "{chord:?} is bound twice"
                );
            }
        }
    }
}
