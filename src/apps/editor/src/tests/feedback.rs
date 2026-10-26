//! Reporting a bug and sending feedback, from every way in: the dialog, an
//! internal error's toast, an unsupported error's "Ask for it", an agent's
//! call. A test editor has no endpoint, so nothing ever leaves the machine:
//! a report fails as unsent, which is the path the user can save it from.

use super::{click_label, is_shown, place};
use crate::command::{CommandCompletion, CommandOutput};
use crate::feedback::{FeedbackKind, UnsentReport};
use crate::test_harness::TestEditor;
use egui::Pos2;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;
use utils::{ErrorKind, internal_error, unsupported_error};

fn json_of(completion: CommandCompletion) -> serde_json::Value {
    match completion {
        CommandCompletion::Done(CommandOutput::Json(json)) => json,
        other => panic!("expected JSON, got {other:?}"),
    }
}

/// What an agent shows its user before asking: a bug report carries the
/// project unless left out, feedback carries neither it nor a log.
#[test]
fn a_preview_holds_what_would_be_sent() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);

    let bug = json_of(
        editor
            .run_command_from_json("feedback.preview", json!({ "message": "it broke" }))
            .unwrap(),
    );
    assert_eq!(bug["kind"], "bug");
    assert_eq!(
        bug["project"]["scenes"][0]["nodes"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert!(
        bug["version"]
            .as_str()
            .is_some_and(|version| !version.is_empty())
    );

    let without_project = json_of(
        editor
            .run_command_from_json(
                "feedback.preview",
                json!({ "message": "it broke", "attach_project": false }),
            )
            .unwrap(),
    );
    assert!(without_project["project"].is_null());

    let feedback = json_of(
        editor
            .run_command_from_json(
                "feedback.preview",
                json!({ "kind": "feedback", "message": "more nodes please" }),
            )
            .unwrap(),
    );
    assert!(feedback["project"].is_null() && feedback["log"].is_null());
}

/// A report says something: an empty one is refused, not sent.
#[test]
fn an_empty_report_is_not_sent() {
    let mut editor = TestEditor::new();
    let completion = editor
        .run_command_from_json("feedback.send", json!({ "message": "  " }))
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
        "Attach my project (the node graph only - no images or videos)"
    ));
    let send_is_disabled = |editor: &TestEditor| {
        editor
            .ui()
            .get_by_label("Send")
            .accesskit_node()
            .is_disabled()
    };
    assert!(send_is_disabled(&editor));
    editor
        .ui()
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .click();
    editor.settle();
    editor
        .ui()
        .get_by_role(egui::accesskit::Role::MultilineTextInput)
        .type_text("the preview stays black");
    editor.settle();
    assert!(!send_is_disabled(&editor));
}
