use crate::command::commands::debug_options::Set;
use crate::command::commands::profiler::{
    ReadScopeTimings, StartRecording, StopRecording, StopRecordingAndWriteTrace,
};
use crate::command::{CommandCompletion, CommandOutput};
use crate::debug_options::PROFILER_SCOPE_TIMINGS;
use crate::test_harness::TestEditor;

fn is_unavailable(completion: CommandCompletion) -> bool {
    matches!(completion, CommandCompletion::Unavailable { .. })
}

fn json(completion: CommandCompletion) -> serde_json::Value {
    match completion {
        CommandCompletion::Done(CommandOutput::Json(json)) => json,
        _ => panic!("expected a JSON answer"),
    }
}

#[test]
fn a_recording_answers_the_frames_it_timed() {
    let mut editor = TestEditor::new();
    editor
        .run_command(StartRecording { with_trace: false })
        .unwrap();
    editor.step();
    let report = json(editor.run_command(StopRecording).unwrap());
    let scopes = report["scopes"].as_array().unwrap();
    assert!(
        scopes.iter().any(|timing| timing["scope"] == "ui"),
        "{report}"
    );
    assert!(is_unavailable(
        editor.run_command(ReadScopeTimings).unwrap()
    ));
}

/// Starting again would drop the client's recording, and its trace with it.
#[test]
fn a_second_start_is_refused_while_one_records() {
    let mut editor = TestEditor::new();
    editor
        .run_command(StartRecording { with_trace: true })
        .unwrap();
    assert!(is_unavailable(
        editor
            .run_command(StartRecording { with_trace: false })
            .unwrap()
    ));
}

#[test]
fn a_trace_is_written_only_for_a_recording_that_kept_one() {
    let folder = tempfile::tempdir().unwrap();
    let trace_out = folder.path().join("traces").join("trace.json");
    let mut editor = TestEditor::new();
    editor
        .run_command(StartRecording { with_trace: false })
        .unwrap();
    let without_trace = editor
        .run_command(StopRecordingAndWriteTrace {
            trace_out: trace_out.clone(),
        })
        .unwrap();
    assert!(is_unavailable(without_trace));
    editor.run_command(StopRecording).unwrap();

    editor
        .run_command(StartRecording { with_trace: true })
        .unwrap();
    editor.step();
    editor
        .run_command(StopRecordingAndWriteTrace {
            trace_out: trace_out.clone(),
        })
        .unwrap();
    editor.settle();
    let trace: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&trace_out).unwrap()).unwrap();
    assert!(!trace["traceEvents"].as_array().unwrap().is_empty());
}

#[test]
fn closing_the_window_leaves_the_commands_recording_running() {
    let mut editor = TestEditor::new();
    let switch = |editor: &mut TestEditor, value| {
        editor
            .run_command(Set {
                id: PROFILER_SCOPE_TIMINGS.id.to_owned(),
                value,
            })
            .unwrap();
        editor.step();
    };
    switch(&mut editor, true);
    editor
        .run_command(StartRecording { with_trace: false })
        .unwrap();
    switch(&mut editor, false);
    assert!(!is_unavailable(
        editor.run_command(ReadScopeTimings).unwrap()
    ));
}
