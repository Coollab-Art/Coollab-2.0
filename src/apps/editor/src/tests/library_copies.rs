//! A project runs its own copies of the library's nodes: it keeps working
//! whatever happens to the library, and takes a newer version only when the
//! user accepts it.

use super::{place, reload_node_file, switcher_with_cards, undo};
use crate::command::CommandCompletion;
use crate::command::commands::{canvas, scene};
use crate::document::NodeId;
use crate::document::test_support::{POST_PROCESS_REORDERED, def_id};
use crate::test_harness::TestEditor;
use egui::Pos2;

fn input_names(editor: &TestEditor, node: NodeId) -> Vec<String> {
    editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .input_pins()
        .iter()
        .map(|pin| pin.name().to_owned())
        .collect()
}

/// Shows `node` in the preview, which compiles it.
fn preview(editor: &mut TestEditor, node: NodeId) {
    editor
        .run_command(canvas::Select {
            nodes: [node].into(),
        })
        .unwrap();
    editor.settle();
}

#[test]
fn placing_one_node_twice_makes_one_copy() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));
    assert_eq!(editor.document().copies().count(), 1);
}

/// Its library file deleted, a node keeps compiling, and so after a restart.
#[test]
fn a_node_outlives_its_library_file() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    editor
        .scene_library_mut()
        .remove_node(&def_id("float_then_image.fs"));
    preview(&mut editor, node);
    assert!(editor.take_error().is_none());

    let mut editor = editor.restart();
    editor
        .scene_library_mut()
        .remove_node(&def_id("float_then_image.fs"));
    assert!(input_names(&editor, node).contains(&"amount".to_owned()));
    preview(&mut editor, node);
    assert!(editor.take_error().is_none());
}

/// Editing the library file changes nothing until the update is accepted,
/// which undo takes back.
#[test]
fn a_library_change_applies_only_once_accepted() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    let before = input_names(&editor, node);

    reload_node_file(&mut editor, "float_then_image.fs", POST_PROCESS_REORDERED);
    assert_eq!(input_names(&editor, node), before);

    editor.run_command(scene::UpdateAllFromLibrary).unwrap();
    assert!(input_names(&editor, node).contains(&"strength".to_owned()));
    assert!(matches!(
        editor.run_command(scene::UpdateAllFromLibrary).unwrap(),
        CommandCompletion::Unavailable { .. }
    ));

    undo(&mut editor);
    assert_eq!(input_names(&editor, node), before);
}

#[test]
fn a_switchers_cards_outlive_their_library_files() {
    let mut editor = TestEditor::new();
    let switcher = switcher_with_cards(&mut editor, 2);
    editor.settle();

    let mut editor = editor.restart();
    editor
        .scene_library_mut()
        .remove_node(&def_id("generator.fs"));
    preview(&mut editor, switcher);
    assert!(editor.take_error().is_none());
}
