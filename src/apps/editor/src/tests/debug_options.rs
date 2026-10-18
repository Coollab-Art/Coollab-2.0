use super::click_label;
use crate::command::commands::debug_options::{ResetAll, Set};
use crate::debug_options::{LOG_RECOMPILES, TASKS_MONITOR, label};
use crate::test_harness::TestEditor;
use egui_kittest::kittest::Queryable;

fn switch_on(editor: &mut TestEditor, id: &str) {
    editor
        .run_command(Set {
            id: id.to_owned(),
            value: true,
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
