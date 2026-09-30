//! Keyboard shortcuts, as commands. A chord names a command; pressing it
//! issues one, the same way a button or a gesture does.
//!
//! A chord says whether it means a *character* or a *key position*. `Ctrl+S`
//! is meaningful as a character and should stay `Ctrl+S` on every layout;
//! `WASD` is meaningful as a square under the left hand and should stay one
//! on AZERTY, where the letters differ. The choice belongs to the binding,
//! not the command: a command has no intrinsic preference.

use super::{CoalesceKey, CommandQueue, commands};
use crate::node_graph::NodeGraphState;
use egui::{Key, Modifiers, Vec2};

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
    #[allow(dead_code)]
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
    /// repeat - what a nudge wants.
    fn consume(self, ui: &egui::Ui) -> bool {
        match self.key {
            KeySpec::Logical(key) => ui.input_mut(|input| input.consume_key(self.modifiers, key)),
            KeySpec::Physical(key) => ui.input_mut(|input| {
                let pressed = input.events.iter().position(|event| {
                    matches!(
                        event,
                        egui::Event::Key {
                            physical_key,
                            key: logical,
                            pressed: true,
                            modifiers,
                            ..
                        } if physical_key.unwrap_or(*logical) == key
                            && modifiers.matches_exact(self.modifiers)
                    )
                });
                if let Some(index) = pressed {
                    input.events.remove(index);
                }
                pressed.is_some()
            }),
        }
    }

    /// Whether the chord's key was released this frame - the edit-done signal
    /// for a held key.
    fn released(self, ui: &egui::Ui) -> bool {
        let key = match self.key {
            KeySpec::Logical(key) | KeySpec::Physical(key) => key,
        };
        ui.input(|input| input.key_released(key))
    }
}

/// Redo has two popular chords; both are honoured, Ctrl+Y first because it
/// is the primary one on Windows and Linux. macOS expects Cmd+Shift+Z, so
/// "primary" will want to be per platform once the palette shows shortcuts.
pub const UNDO: Chord = Chord::logical(Modifiers::COMMAND, Key::Z);
pub const PALETTE: Chord = Chord::logical(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::P);
pub const REDO: [Chord; 2] = [
    Chord::logical(Modifiers::COMMAND, Key::Y),
    Chord::logical(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z),
];

/// How far one arrow-key press nudges the selected nodes, in graph units.
const NUDGE: f32 = 10.0;

/// Reads this frame's keys and issues the commands they are bound to. Nothing
/// happens while a text field has the keyboard: Ctrl+Z there is the field's.
pub fn issue_shortcut_commands(
    ui: &egui::Ui,
    node_graph: &NodeGraphState,
    commands: &mut CommandQueue,
) {
    // The palette's own chord works from anywhere - it is how the palette
    // is reached - but the rest is left to whatever text field has the
    // keyboard: Ctrl+Z there is the field's.
    if PALETTE.consume(ui) {
        commands.push(commands::palette::Toggle);
    }
    if ui.ctx().egui_wants_keyboard_input() {
        return;
    }
    if UNDO.consume(ui) {
        commands.push(commands::history::Undo);
    }
    if REDO.iter().any(|chord| chord.consume(ui)) {
        commands.push(commands::history::Redo);
    }

    // Arrow keys nudge the selection. Every repeat is a command; they
    // coalesce into one undo entry, which the key's release closes.
    let selection = &node_graph.canvas.selection().nodes;
    let arrows = [
        (Key::ArrowLeft, Vec2::new(-NUDGE, 0.0)),
        (Key::ArrowRight, Vec2::new(NUDGE, 0.0)),
        (Key::ArrowUp, Vec2::new(0.0, -NUDGE)),
        (Key::ArrowDown, Vec2::new(0.0, NUDGE)),
    ];
    for (key, delta) in arrows {
        let chord = Chord::logical(Modifiers::NONE, key);
        if !selection.is_empty() && chord.consume(ui) {
            commands.push(commands::graph::MoveNodesBy {
                nodes: selection.clone(),
                delta,
            });
        }
        if chord.released(ui) {
            commands.push(commands::history::EndEntry {
                key: CoalesceKey::NodePositions(selection.clone()),
            });
        }
    }
}
