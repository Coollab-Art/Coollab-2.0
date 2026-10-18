//! Quitting as `tasks_to_handle_before_quitting` says: what must finish keeps the app alive
//! after the window has gone, and what quitting would lose is asked about.

use super::place;
use crate::command::{Command, CommandCompletion, CommandOutput, commands};
use crate::preview_png::{ExportPng, WriteMode};
use crate::quit::Quit;
use crate::test_harness::TestEditor;
use egui::Pos2;
use tasks::TaskEnd;
use utils::ImageSize;

#[test]
fn quitting_with_nothing_to_lose_does_not_ask() {
    let mut editor = TestEditor::new();
    editor.run_command(commands::process::Quit).unwrap();
    assert!(editor.is_quitting());
    assert!(editor.may_exit());
}

#[test]
fn quitting_during_an_export_asks_and_quitting_anyway_cancels_it() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    let folder = tempfile::tempdir().unwrap();
    let export = editor
        .tasks()
        .spawn(ExportPng::new(
            folder.path().join("image.png"),
            ImageSize::new(4, 4).unwrap(),
            Default::default(),
            WriteMode::Replace,
        ))
        .unwrap();
    // Held queued, so it is still running when the user quits.
    editor.tasks().pause(export.id());

    // Run frame by frame: the editor never settles while the export's
    // progress bar is up.
    // A client is told what quitting would lose, to choose between waiting
    // and quitting anyway.
    let answer = run_in_one_frame(&mut editor, Box::new(commands::process::Quit));
    let CommandCompletion::Done(CommandOutput::Json(answer)) = answer else {
        panic!("expected JSON, got {answer:?}");
    };
    assert_eq!(answer["quitting"], false);
    assert_eq!(answer["would_lose"][0]["task"], export.id().0);
    assert!(matches!(editor.quit(), Quit::Asking));
    assert!(!editor.is_quitting());

    run_in_one_frame(&mut editor, Box::new(commands::process::QuitAnyway));
    assert!(editor.is_quitting());
    let output = (0..5000)
        .find_map(|_| {
            editor.step();
            std::thread::sleep(std::time::Duration::from_millis(1));
            export.try_end()
        })
        .expect("the cancelled export ends");
    assert!(matches!(output, TaskEnd::Cancelled));
}

fn run_in_one_frame(editor: &mut TestEditor, command: Box<dyn Command>) -> CommandCompletion {
    let mut answer = editor.request(command);
    editor.step();
    let completion = answer.try_recv().unwrap().unwrap();
    assert!(matches!(completion, CommandCompletion::Done(_)));
    completion
}

#[test]
fn quitting_when_done_waits_for_the_export_then_quits() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    let folder = tempfile::tempdir().unwrap();
    let export = editor
        .tasks()
        .spawn(ExportPng::new(
            folder.path().join("image.png"),
            ImageSize::new(4, 4).unwrap(),
            Default::default(),
            WriteMode::Replace,
        ))
        .unwrap();
    editor.tasks().pause(export.id());

    run_in_one_frame(&mut editor, Box::new(commands::process::QuitWhenDone));
    assert!(matches!(editor.quit(), Quit::WhenDone));

    editor.tasks().resume(export.id());
    let quitting = (0..5000).any(|_| {
        editor.step();
        std::thread::sleep(std::time::Duration::from_millis(1));
        editor.is_quitting()
    });
    assert!(quitting);
    assert!(matches!(export.try_end(), Some(TaskEnd::Done(_))));
}
