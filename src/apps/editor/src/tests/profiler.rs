use super::place;
use crate::command::CommandCompletion;
use crate::command::commands::debug_options::Set;
use crate::command::commands::graph;
use crate::command::commands::profiler::{
    ReadFrameTimes, ReadPreviewCosts, ReadScopeTimings, StartRecording, StopRecording,
    StopRecordingAndWriteTrace,
};
use crate::debug_options::{PROFILER_OP_PROFILE, PROFILER_SCOPE_TIMINGS};
use crate::test_harness::TestEditor;
use egui_kittest::kittest::Queryable;
use slots::SlotId;
use slots::prelude::{NumberValue, Value};
use utils::DebugOptionValue;

fn is_unavailable(completion: CommandCompletion) -> bool {
    matches!(completion, CommandCompletion::Unavailable { .. })
}

#[test]
fn a_recording_answers_the_frames_it_timed() {
    let mut editor = TestEditor::new();
    editor
        .run_command(StartRecording { with_trace: false })
        .unwrap();
    editor.step();
    let report = editor.run_command_json(StopRecording);
    let scopes = report["scopes"].as_array().unwrap();
    assert!(
        scopes.iter().any(|timing| timing["scope"] == "ui"),
        "{report}"
    );
    assert!(is_unavailable(
        editor.try_run_command(ReadScopeTimings).unwrap()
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
            .try_run_command(StartRecording { with_trace: false })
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
        .try_run_command(StopRecordingAndWriteTrace {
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
                value: DebugOptionValue::Switch(value),
            })
            .unwrap();
        editor.step();
    };
    switch(&mut editor, true);
    editor
        .run_command(StartRecording { with_trace: false })
        .unwrap();
    switch(&mut editor, false);
    editor.run_command(ReadScopeTimings).unwrap();
}

/// The preview is profiled every frame: its ops, and each UiNode's time.
#[test]
fn the_op_profile_answers_the_previews_ops_and_nodes() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", egui::Pos2::ZERO);
    // The preview is still by now: a value set after a frame's preview is
    // rendered by the next frame, the one the read runs in.
    let mut answer = editor.queue_command(graph::SetSlotValue {
        node,
        slot: SlotId::new("amount").unwrap(),
        value: Some(Value::Number(NumberValue(0.75))),
    });
    editor.step();
    answer
        .try_recv()
        .expect("the command ran in that frame")
        .unwrap();
    let profile = editor.run_command_json(ReadPreviewCosts);
    assert_eq!(profile["last_frame"], "ran", "{profile}");
    assert!(
        profile["ops"].as_array().is_some_and(|ops| !ops.is_empty()),
        "{profile}"
    );

    // Its GPU times come back a few frames late. Awaited from the frame that
    // ran: a still preview's UiNode is forgotten once its kept frames all
    // reused its call.
    let mut profile = serde_json::Value::Null;
    editor.step_until("the profile has the node's time", |editor| {
        profile = editor.run_command_json(ReadPreviewCosts);
        profile["nodes"]
            .as_array()
            .is_some_and(|nodes| !nodes.is_empty())
    });
    // Beside the Checkerboard standing in for its unwired image, composed into its pass, which
    // is listed at zero rather than forgotten.
    assert!(
        profile["nodes"].as_array().is_some_and(|nodes| nodes
            .iter()
            .any(|listed| listed["name"] == "float_then_image")),
        "{profile}"
    );
}

/// A still preview's frames reuse its call: the profile says so, rather than
/// listing no op as if none were profiled.
#[test]
fn a_still_previews_profile_says_its_call_was_reused() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", egui::Pos2::ZERO);
    editor.settle();
    editor.step();
    let profile = editor.run_command_json(ReadPreviewCosts);
    assert_eq!(profile["last_frame"], "reused", "{profile}");
}

/// The op profile window and the graph's badges draw from the same profile.
/// Of a preview that runs every frame: a still one's badge goes once its
/// kept frames all reused its call, which a slow settle can outlast.
#[test]
fn the_op_profile_window_and_the_performance_badges_draw() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    place(&mut editor, "trail.fs", egui::Pos2::ZERO);
    editor
        .run_command(Set {
            id: PROFILER_OP_PROFILE.id.to_owned(),
            value: DebugOptionValue::Switch(true),
        })
        .unwrap();
    editor.ui().get_by_label("Performance").click();
    editor.settle();
    // The GPU times come back a few frames late.
    editor.step_until("the node's badge reads its time", |editor| {
        editor.ui().query_by_label_contains(" ms - ").is_some()
    });
}

#[test]
fn the_frame_times_count_the_frames_done_and_time_their_ui() {
    let mut editor = TestEditor::new();
    for _ in 0..5 {
        editor.step();
    }
    let frame_times = editor.run_command_json(ReadFrameTimes);
    assert!(
        frame_times["frames"]
            .as_u64()
            .is_some_and(|frames| frames >= 4),
        "{frame_times}"
    );
    let ui = frame_times["phases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|phase| phase["phase"] == "ui")
        .unwrap();
    assert!(
        ui["times"]["median_in_milliseconds"]
            .as_f64()
            .is_some_and(|median| median > 0.0),
        "{frame_times}"
    );
}
