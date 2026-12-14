//! Reporting a bug and sending feedback, from every way in: the dialog, an
//! internal error's toast, an unsupported error's "Ask for it", an agent's
//! call. A test editor has no endpoint, so nothing ever leaves the machine:
//! a report fails as unsent, which is the path the user can save it from.

use super::{click_label, is_shown, place};
use crate::command::CommandCompletion;
use crate::command::commands::profiler::{StartPerformanceReport, StopPerformanceReport};
use crate::command::commands::{history, project};
use crate::feedback::{FeedbackKind, ProjectToSend, UnsentReport};
use crate::performance_report::LONGEST_RECORDING;
use crate::project::MANIFEST;
use crate::test_harness::{TestEditor, json_answer};
use egui::Pos2;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;
use utils::{ErrorKind, internal_error, unsupported_error};

/// What an agent shows its user before asking: a bug report carries the
/// project unless left out, feedback carries neither it nor a log.
#[test]
fn a_preview_holds_what_would_be_sent() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);

    let bug = json_answer(
        editor.run_command_from_json("feedback.preview", json!({ "message": "it broke" })),
    );
    assert_eq!(bug["kind"], "bug");
    assert!(
        bug["project"]["bytes"]
            .as_u64()
            .is_some_and(|bytes| bytes > 0)
    );
    assert!(
        bug["version"]
            .as_str()
            .is_some_and(|version| !version.is_empty())
    );

    let without_project = json_answer(editor.run_command_from_json(
        "feedback.preview",
        json!({ "message": "it broke", "attach_project": false }),
    ));
    assert!(without_project["project"].is_null());

    let feedback = json_answer(editor.run_command_from_json(
        "feedback.preview",
        json!({ "kind": "feedback", "message": "more nodes please" }),
    ));
    assert!(feedback["project"].is_null() && feedback["log"].is_null());
}

/// The project a bug report sends, redacted, opens as a project of its own,
/// holding what the user had, and goes on being edited, undone and saved like
/// any other - though its history before the report is gone.
#[test]
fn a_bug_report_s_project_opens_and_is_edited() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let files = ProjectToSend::of(editor.document())
        .unwrap()
        .into_files()
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    for (path, bytes) in &files {
        let path = folder.path().join(path);
        utils::create_folder(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    editor.run_command(project::New).unwrap();
    editor
        .run_command(project::Open {
            path: folder.path().join(MANIFEST),
        })
        .unwrap();
    assert_eq!(editor.shown_graph().nodes().count(), 1);
    place(&mut editor, "generator.fs", Pos2::new(100.0, 0.0));
    editor.settle();
    editor.run_command(history::Undo).unwrap();
    editor.settle();
    assert_eq!(editor.shown_graph().nodes().count(), 1);
    editor.run_command(history::Redo).unwrap();
    editor.settle();
    let editor = editor.restart();
    assert_eq!(editor.shown_graph().nodes().count(), 2);
}

/// A report says something: an empty one is refused, not sent.
#[test]
fn an_empty_report_is_not_sent() {
    let mut editor = TestEditor::new();
    let completion = editor
        .try_run_command_from_json("feedback.send", json!({ "message": "  " }))
        .unwrap();
    assert!(matches!(completion, CommandCompletion::Unavailable { .. }));
}

/// An email the endpoint would refuse, the whole report with it, is refused
/// before sending (report `2026-12-09-fd9eaadb`).
#[test]
fn a_report_with_a_wrong_email_is_not_sent() {
    let mut editor = TestEditor::new();
    let completion = editor
        .try_run_command_from_json(
            "feedback.send",
            json!({ "message": "it broke", "email": "Jane Doe" }),
        )
        .unwrap();
    assert!(matches!(completion, CommandCompletion::Unavailable { .. }));
}

/// The one-click report of a bug of ours: Send goes through
/// `feedback.send`, and a report that could not be sent can be saved.
#[test]
fn an_internal_error_is_reported_from_its_toast() {
    let mut editor = TestEditor::new();
    editor
        .errors
        .report(internal_error!("something of ours broke"), None);
    editor.settle();
    assert_eq!(
        editor.take_error().map(|error| error.kind()),
        Some(ErrorKind::Internal)
    );

    editor.ui().get_by_label("Send the report").click();
    let mut unsent = None;
    editor.step_until("the report fails as unsent", |editor| {
        unsent = editor.take_error();
        unsent.is_some()
    });
    let unsent = unsent.unwrap();
    assert!(unsent.find::<UnsentReport>().is_some(), "{unsent:?}");
    editor.settle();
    assert!(is_shown(&editor, "Save the report as a .zip..."));
    // The reported toast went with its Send.
    assert!(!is_shown(&editor, "Send the report"));
}

/// A feature we lack: asking for it opens the feedback tab, the error
/// already in it.
#[test]
fn an_unsupported_error_asks_for_the_feature() {
    let mut editor = TestEditor::new();
    editor
        .errors
        .report(unsupported_error!("ISF version '3'"), None);
    editor.settle();
    assert!(editor.take_error().is_some());

    click_label(&mut editor, "Ask for it");
    let dialog = &editor.feedback_dialog();
    assert!(dialog.open);
    assert_eq!(dialog.draft.kind, FeedbackKind::Feedback);
    assert!(
        dialog
            .draft
            .about
            .as_deref()
            .is_some_and(|about| about.contains("ISF version"))
    );
}

/// Help > Report a bug... opens the bug tab, whose Send waits for a message.
#[test]
fn the_bug_tab_sends_once_something_is_written() {
    let mut editor = TestEditor::new();
    click_label(&mut editor, "Help");
    click_label(&mut editor, "Report a bug...");
    assert!(is_shown(
        &editor,
        "Attach my project (its graphs and tables - no images or videos)"
    ));
    let send_is_disabled = |editor: &TestEditor| {
        editor
            .ui()
            .get_by_label("Send")
            .accesskit_node()
            .is_disabled()
    };
    assert!(send_is_disabled(&editor));
    // By its placeholder: the Inspector's scene description is a multiline
    // field too.
    editor.type_into(
        "What happened, and what were you doing?",
        "the preview stays black",
    );
    assert!(!send_is_disabled(&editor));
}

/// What the user records rides with the bug report the stop opens: every
/// measure, and the user's home folder written `~`.
#[test]
fn a_performance_report_bundles_every_measure_and_rides_with_a_bug_report() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.run_command(StartPerformanceReport).unwrap();
    for _ in 0..5 {
        editor.step();
    }
    let stopped = editor.run_command_json(StopPerformanceReport);
    assert!(stopped["bytes"].as_u64().is_some_and(|bytes| bytes > 0));
    assert!(editor.feedback_dialog().open);
    assert!(editor.feedback_dialog().draft.attach_performance);

    let bundle: serde_json::Value =
        serde_json::from_str(&editor.performance_bundle().unwrap().json).unwrap();
    for part in [
        "frame_times",
        "tasks",
        "preview_costs",
        "counters",
        "debug_options_on",
    ] {
        assert!(!bundle["editor"][part].is_null(), "no {part} in {bundle}");
    }
    assert!(bundle["system"].is_string());
    assert!(bundle["scopes"]["scopes"].is_array(), "{bundle}");
    assert!(bundle["recording_started_at"].is_string());
    if let Some(home) = dirs::home_dir().and_then(|home| home.to_str().map(str::to_owned)) {
        // As JSON writes it, a Windows path's backslashes doubled.
        let escaped = serde_json::to_string(&home).unwrap();
        let json = &editor.performance_bundle().unwrap().json;
        assert!(!json.contains(escaped.trim_matches('"')));
    }

    let preview = json_answer(editor.run_command_from_json(
        "feedback.preview",
        json!({ "message": "it is slow", "attach_performance": true }),
    ));
    assert!(
        preview["performance"]["bytes"]
            .as_u64()
            .is_some_and(|bytes| bytes > 0)
    );
    let without = json_answer(
        editor.run_command_from_json("feedback.preview", json!({ "message": "it is slow" })),
    );
    assert!(without["performance"].is_null());
}

/// The user forgot it, or the editor sat idle: it stops by itself, and the
/// bug report opens.
#[test]
fn a_performance_report_stops_by_itself() {
    let mut editor = TestEditor::new();
    editor.run_command(StartPerformanceReport).unwrap();
    editor.advance(LONGEST_RECORDING);
    editor.step_until("the report was offered", |editor| {
        editor.performance_bundle().is_some()
    });
    assert!(editor.feedback_dialog().open);
}
