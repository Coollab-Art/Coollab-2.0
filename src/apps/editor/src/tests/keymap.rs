use super::{click_label, is_shown};
use crate::test_harness::TestEditor;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};

/// The nodes menu lists the library's scenes by name.
const A_NODE_IN_THE_MENU: &str = "generator";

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
    // The Inspector's, showing the scene while nothing is selected.
    editor.focus_text_field("Add a keyword");

    editor.ui().key_press(Key::A);
    editor.settle();
    assert!(!is_shown(&editor, A_NODE_IN_THE_MENU));
}

#[test]
fn undo_and_redo_with_nothing_to_do_are_silent() {
    let mut editor = TestEditor::new();
    editor.ui().key_press_modifiers(Modifiers::COMMAND, Key::Z);
    editor.ui().key_press_modifiers(Modifiers::COMMAND, Key::Y);
    editor.settle();
    // The chords did reach the commands, which refused.
    assert_eq!(
        editor.log().matches("nothing_to_do").count(),
        2,
        "{}",
        editor.log()
    );
    assert!(editor.notices().is_empty(), "{:?}", editor.notices());
}

/// How the palette is reached, so it works from a text field too.
#[test]
fn the_palette_opens_while_typing() {
    let mut editor = TestEditor::new();
    // The Inspector's, showing the scene while nothing is selected.
    editor.focus_text_field("Add a keyword");

    editor
        .ui()
        .key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::P);
    editor.settle();
    assert!(editor.palette().is_open());
}

#[test]
fn a_menu_button_shows_its_shortcut() {
    let mut editor = TestEditor::new();
    click_label(&mut editor, "File");
    // Ctrl+E: its own E, then the chord's.
    let shows_its_chord = editor.ui().query_by(|node| {
        node.label().is_some_and(|label| {
            label.contains("Export image") && label.matches('E').count() >= 2
        })
    });
    assert!(shows_its_chord.is_some());
}

/// A menu item whose command can't run is greyed, as its palette row is.
#[test]
fn a_menu_item_that_cannot_run_is_greyed() {
    let mut editor = TestEditor::new();
    click_label(&mut editor, "File");
    // A test's editor has no window to show the file picker in.
    let save_as = editor
        .ui()
        .query_by(|node| {
            node.label()
                .is_some_and(|label| label.starts_with("Save project as"))
        })
        .expect("the Save project as item");
    assert!(save_as.accesskit_node().is_disabled());
}
