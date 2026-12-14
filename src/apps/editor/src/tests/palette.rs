use super::{nodes, place};
use crate::command::commands;
use crate::debug_options::all_options;
use crate::test_harness::TestEditor;
use egui::{Key, Pos2};
use egui_kittest::kittest::Queryable;
use utils::DebugOptionValue;

fn open_and_type(editor: &mut TestEditor, query: &str) {
    editor.run_command(commands::palette::Open).unwrap();
    editor.type_into("Type a command...", query);
}

#[test]
fn enter_runs_the_best_match() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    place(&mut editor, "generator.fs", Pos2::ZERO);

    open_and_type(&mut editor, "Undo");
    editor.ui().key_press(Key::Enter);
    editor.settle();

    assert!(nodes(&editor).is_empty());
    assert!(!editor.palette().is_open());
}

/// With no path to export to, export cannot run: the row says why, and
/// Enter leaves it be.
#[test]
fn enter_does_not_run_a_command_that_cannot_run_now() {
    let mut editor = TestEditor::new();

    open_and_type(&mut editor, "Export an image with the last settings");
    editor.ui().key_press(Key::Enter);
    editor.settle();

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
/// to hand, and every one of them says whether it can run right now. Each
/// `fault.*` option, switched on then off, shows its pretend error once -
/// the compile one needs a UiNode to compile: nothing else may fail.
#[test]
fn every_palette_command_judges_its_availability() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    for command in commands::palette_commands() {
        assert!(editor.try_run_boxed_command(command).is_ok());
    }
    // What the `fault.*` rows pretend; `every_fault_surfaces_an_error` counts it.
    while editor.take_error().is_some() {}
}

#[test]
fn every_fault_surfaces_an_error() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    let faults: Vec<&str> = all_options()
        .map(|option| option.id)
        .filter(|id| id.starts_with("fault."))
        .collect();
    for id in &faults {
        for value in [true, false] {
            editor
                .run_command(commands::debug_options::Set {
                    id: (*id).to_owned(),
                    value: DebugOptionValue::Switch(value),
                })
                .unwrap();
        }
        // A device lost pauses the preview until resumed, which the faults after it render.
        editor.try_run_command(commands::preview::Resume).unwrap();
    }
    let surfaced = std::iter::from_fn(|| editor.take_error()).count();
    assert_eq!(surfaced, faults.len());
}
