//! `window.ui_tree` and `window.click`, as an agent sends them.

use super::is_shown;
use crate::command::commands::image_export_dialog;
use crate::command::{CommandCompletion, CommandOutput};
use crate::debug_options::{TASKS_MONITOR, label};
use crate::test_harness::TestEditor;
use serde_json::json;

#[test]
fn a_click_by_label_lands_on_the_widget() {
    let mut editor = TestEditor::new();
    editor
        .run_command_from_json("window.click", json!({ "widget": { "label": "Debug" } }))
        .unwrap();
    assert!(is_shown(&editor, &label(&TASKS_MONITOR)));
}

#[test]
fn the_tree_describes_what_is_on_screen() {
    let mut editor = TestEditor::new();
    editor.run_command(image_export_dialog::Open).unwrap();

    let CommandCompletion::Done(CommandOutput::Json(tree)) = editor
        .run_command_from_json("window.ui_tree", json!({}))
        .unwrap()
    else {
        panic!("the tree is JSON");
    };
    assert!(tree.to_string().contains("\"Export image\""));
}
