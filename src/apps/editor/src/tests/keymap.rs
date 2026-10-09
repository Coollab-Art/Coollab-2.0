use super::{click_label, is_shown};
use crate::command::commands;
use crate::test_harness::TestEditor;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;

/// The nodes menu lists the library's nodes by name.
const A_NODE_IN_THE_MENU: &str = "generator.fs";

#[test]
fn a_opens_the_nodes_menu() {
    let mut editor = TestEditor::new();
    editor.ui().key_press(Key::A);
    editor.settle();
    assert!(is_shown(&editor, A_NODE_IN_THE_MENU));
}

/// A text field has the keyboard: the key is the field's.
#[test]
fn a_does_nothing_while_typing() {
    let mut editor = TestEditor::new();
    editor
        .run_command(commands::image_export_dialog::Open)
        .unwrap();
    editor.ui().get_by_role(Role::TextInput).focus();
    editor.settle();

    editor.ui().key_press(Key::A);
    editor.settle();
    assert!(!is_shown(&editor, A_NODE_IN_THE_MENU));
}

/// How the palette is reached, so it works from a text field too.
#[test]
fn the_palette_opens_while_typing() {
    let mut editor = TestEditor::new();
    editor
        .run_command(commands::image_export_dialog::Open)
        .unwrap();
    editor.ui().get_by_role(Role::TextInput).focus();
    editor.settle();

    editor
        .ui()
        .key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::P);
    editor.settle();
    assert!(editor.palette().is_open());
}

#[test]
fn a_menu_button_shows_its_shortcut() {
    let mut editor = TestEditor::new();
    click_label(&mut editor, "Edit");
    let shows_its_chord = editor.ui().query_by(|node| {
        node.label()
            .is_some_and(|label| label.contains("Undo") && label.contains('Z'))
    });
    assert!(shows_its_chord.is_some());
}
