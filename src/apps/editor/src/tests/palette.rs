use super::{nodes, place};
use crate::command::commands;
use crate::test_harness::TestEditor;
use egui::{Key, Pos2};
use egui_kittest::kittest::Queryable;

fn open_and_type(editor: &mut TestEditor, query: &str) {
    editor.run_command(commands::palette::Open).unwrap();
    editor.ui().event(egui::Event::Text(query.to_owned()));
    editor.settle();
}

#[test]
fn enter_runs_the_best_match() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);

    open_and_type(&mut editor, "Undo");
    editor.ui().key_press(Key::Enter);
    editor.settle();

    assert!(nodes(&editor).is_empty());
    assert!(!editor.palette().is_open());
}

/// Export never replaces a file, so with one at the path it cannot run: the
/// row says why, and Enter leaves it be.
#[test]
fn enter_does_not_run_a_command_that_cannot_run_now() {
    let mut editor = TestEditor::new();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("image.png");
    std::fs::write(&path, "not an image").unwrap();
    editor
        .run_command(commands::image_export_dialog::Set {
            width: None,
            height: None,
            path: Some(path.clone()),
        })
        .unwrap();

    open_and_type(&mut editor, "Export an image with the last settings");
    editor.ui().key_press(Key::Enter);
    editor.settle();

    assert_eq!(std::fs::read(&path).unwrap(), b"not an image");
    assert!(editor.palette().is_open());
}

#[test]
fn the_last_command_run_is_listed_first() {
    let mut editor = TestEditor::new();
    open_and_type(&mut editor, "Reset all debug options");
    editor.ui().key_press(Key::Enter);
    editor.settle();

    editor.run_command(commands::palette::Open).unwrap();
    let recent = editor.ui().get_by_label("Reset all debug options").rect();
    // First in the list when nothing was run.
    let first = editor.ui().get_by_label("Undo").rect();
    assert!(recent.top() < first.top());
}

/// The palette offers exactly the commands a user can run with nothing else
/// to hand, and every one of them says whether it can run right now.
#[test]
fn every_palette_command_judges_its_availability() {
    let mut editor = TestEditor::new();
    for command in commands::palette_commands() {
        assert!(editor.run_boxed_command(command).is_ok());
    }
}
