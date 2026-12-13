use super::{click_label, place};
use crate::command::CommandCompletion;
use crate::command::commands::debug_options::{ResetAll, Set};
use crate::command::commands::graph;
use crate::debug_options::{LOG_RECOMPILES, TASKS_MONITOR, VALUE_CHANGES, label};
use crate::test_harness::TestEditor;
use compiler::debug_options::BAKES_FORCE;
use egui::Pos2;
use egui_kittest::kittest::Queryable;
use slots::SlotId;
use slots::prelude::{NumberValue, Value};
use utils::DebugOptionValue;

fn switch_on(editor: &mut TestEditor, id: &str) {
    editor
        .run_command(Set {
            id: id.to_owned(),
            value: DebugOptionValue::Switch(true),
        })
        .unwrap();
}

#[test]
fn an_option_switched_on_is_still_on_after_a_restart() {
    let mut editor = TestEditor::new();
    switch_on(&mut editor, LOG_RECOMPILES.id);

    let _editor = editor.restart();
    assert!(LOG_RECOMPILES.is_on());
}

#[test]
fn resetting_switches_every_option_off_for_good() {
    let mut editor = TestEditor::new();
    switch_on(&mut editor, LOG_RECOMPILES.id);
    switch_on(&mut editor, TASKS_MONITOR.id);
    editor.run_command(ResetAll).unwrap();

    let _editor = editor.restart();
    assert!(!LOG_RECOMPILES.is_on());
    assert!(!TASKS_MONITOR.is_on());
}

/// The menu's checkbox issues the same command a client would, and the
/// window the option stands for opens.
#[test]
fn ticking_an_option_in_the_debug_menu_switches_it_on() {
    let mut editor = TestEditor::new();
    click_label(&mut editor, "Debug");
    click_label(&mut editor, &label(&TASKS_MONITOR));

    assert!(TASKS_MONITOR.is_on());
    // The checkbox and the window's title.
    assert_eq!(
        editor
            .ui()
            .query_all_by_label(&label(&TASKS_MONITOR))
            .count(),
        2
    );
}

/// A value set on an input is listed once a step applied it, with its UiNode's
/// input and who wrote it.
#[test]
fn the_value_changes_window_lists_a_value_set_on_an_input() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor
        .run_command(graph::SetSlotValue {
            node,
            slot: SlotId::new("amount").unwrap(),
            value: Some(Value::Number(NumberValue(0.75))),
        })
        .unwrap();
    switch_on(&mut editor, VALUE_CHANGES.id);
    editor.settle();

    let ui = editor.ui();
    assert!(ui.query_by_label_contains(": amount (in ").is_some());
    assert!(ui.query_by_label("Document").is_some());
}

/// A choice is set by the name of its value, as an agent spells it, kept after a restart, and
/// refuses on or off - which several of its values would answer.
#[test]
fn a_choice_is_set_by_name_and_refuses_on_or_off() {
    let mut editor = TestEditor::new();
    editor
        .run_command_from_json(
            "debug_options.set",
            serde_json::json!({"id": BAKES_FORCE.id, "value": "never"}),
        )
        .unwrap();
    assert_eq!(BAKES_FORCE.choice(), Some("never"));
    let refused = editor.try_run_command(Set {
        id: BAKES_FORCE.id.to_owned(),
        value: DebugOptionValue::Switch(true),
    });
    assert!(matches!(refused, Ok(CommandCompletion::Unavailable { .. })));

    let _editor = editor.restart();
    assert_eq!(BAKES_FORCE.choice(), Some("never"));
}
