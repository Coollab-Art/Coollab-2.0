//! A project's ISF copy derived off the UI thread: an edit of its file leaves its scene pending,
//! its UiNodes keeping their last pins, until a task lands its new interface; a graph placing it
//! compiles only once it landed. That no projection parses an ISF's GLSL on the UI thread is
//! checked by every editor test, through `isf::ParsedStages::parse`'s guard.

use super::particles::input_names;
use super::{nodes, place, redo, reload_library_file, undo};
use crate::document::test_support::POST_PROCESS_REORDERED;
use crate::document::{NodeId, StoredKind};
use crate::test_harness::TestEditor;
use egui::Pos2;

const FLOAT_THEN_IMAGE: &str = "float_then_image.fs";

/// Whether the interface of the scene the UiNode `node` places is pending.
fn is_pending(editor: &TestEditor, node: NodeId) -> bool {
    let StoredKind::Scene(call) = editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .kind()
        .to_stored()
    else {
        panic!("a UiNode placing a scene");
    };
    let scene = editor.document().compilable_scenes().get(call.scene);
    scene.unwrap().interface().is_pending()
}

/// The edit returns with the scene pending; its interface lands once a task read it.
#[test]
fn an_edited_isf_copy_is_derived_on_a_task_not_in_the_edit() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, FLOAT_THEN_IMAGE, Pos2::ZERO);
    assert!(!is_pending(&editor, node));

    reload_library_file(&mut editor, FLOAT_THEN_IMAGE, POST_PROCESS_REORDERED);
    assert!(is_pending(&editor, node));

    editor.settle();
    assert!(!is_pending(&editor, node));
    assert!(input_names(&editor, node).contains(&"strength".to_owned()));
}

/// No flicker while a file is edited: a scene derived again keeps its last pins meanwhile.
#[test]
fn a_ui_node_keeps_its_pins_while_its_isf_is_pending_again() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, FLOAT_THEN_IMAGE, Pos2::ZERO);
    let before = input_names(&editor, node);

    reload_library_file(&mut editor, FLOAT_THEN_IMAGE, POST_PROCESS_REORDERED);
    assert!(is_pending(&editor, node));
    assert_eq!(input_names(&editor, node), before);
}

/// A compile against an ISF's last interface would be stale on arrival: the preview's compile
/// waits for the new one to land.
#[test]
fn a_compile_starts_only_once_the_isf_it_places_is_derived() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, FLOAT_THEN_IMAGE, Pos2::ZERO);
    let graph = editor.shown_scene();
    let compiled = editor.last_compiled_scene_key();

    reload_library_file(&mut editor, FLOAT_THEN_IMAGE, POST_PROCESS_REORDERED);
    // Its first frame starts the derivation; its result lands on a later one.
    editor.step();
    assert!(is_pending(&editor, node));
    assert_eq!(editor.last_compiled_scene_key(), compiled);

    editor.settle();
    assert!(!is_pending(&editor, node));
    assert_ne!(editor.last_compiled_scene_key(), compiled);
    assert_eq!(
        editor.last_compiled_scene_key(),
        editor.document().compiled_scene_key(graph).ok()
    );
}

/// [`FLOAT_THEN_IMAGE`] after an edit adding a second image, which places its own default.
const WITH_A_SECOND_IMAGE: &str = r#"/*{ "INPUTS": [
    { "NAME": "amount", "TYPE": "float" },
    { "NAME": "inputImage", "TYPE": "image" },
    { "NAME": "secondImage", "TYPE": "image" }
] }*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage) + IMG_THIS_PIXEL(secondImage); }"#;

/// The defaults a landed interface places are off the history, yet undoing and redoing the
/// placement of their UiNode takes them back and brings them back with it.
#[test]
fn the_defaults_placed_when_an_isf_lands_follow_the_undo_and_redo_of_their_owner() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let node = place(&mut editor, FLOAT_THEN_IMAGE, Pos2::ZERO);
    reload_library_file(&mut editor, FLOAT_THEN_IMAGE, WITH_A_SECOND_IMAGE);
    editor.settle();
    let placed = nodes(&editor);
    let owned_by_node = |editor: &TestEditor| {
        (editor.shown_graph().nodes())
            .filter(|(_, ui_node)| {
                (ui_node.payload.owner()).is_some_and(|owner| owner.node() == Some(node))
            })
            .count()
    };
    assert_eq!(owned_by_node(&editor), 2, "each image places its default");

    undo(&mut editor);
    editor.settle();
    assert!(nodes(&editor).is_empty());
    redo(&mut editor);
    editor.settle();
    assert_eq!(nodes(&editor), placed);
    undo(&mut editor);
    editor.settle();
    assert!(nodes(&editor).is_empty());
}
