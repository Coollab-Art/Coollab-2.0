//! The feedback dialog: suggest a feature, say what you don't like, or
//! report a bug. Two tabs, because only two sets of fields exist - an idea
//! and a dislike are both just a message.

use super::links::PRIVACY;
use super::{Draft, FeedbackKind};
use crate::command::{CommandQueue, commands};
use crate::performance_report::PerformanceBundle;
use crate::widgets::{self, Enabled};
use crate::widgets::{TabsDirection, tabs};
use egui::{Button, RichText, Ui};

/// View state of the dialog: open or not, and what is typed in it. Opened by
/// `feedback.open`, closed once the report is sent.
#[derive(Default)]
pub struct FeedbackDialog {
    pub open: bool,
    pub draft: Draft,
}

impl FeedbackDialog {
    /// Opens on `draft`: blank from the menus, prefilled by an agent or by
    /// an error's "Ask for it".
    pub fn open(&mut self, draft: Draft) {
        self.open = true;
        self.draft = draft;
    }
}

pub fn show_feedback_dialog(
    ctx: &egui::Context,
    dialog: &mut FeedbackDialog,
    has_log: bool,
    performance_bundle: Option<&PerformanceBundle>,
    commands: &mut CommandQueue,
) {
    if !dialog.open {
        return;
    }
    let response = egui::Modal::new(egui::Id::new("feedback_dialog")).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.heading("Send feedback");
        ui.label("Suggest a feature, tell us what you don't like, or report a bug.");
        ui.add_space(6.0);
        let draft = &mut dialog.draft;
        tabs(
            ui,
            &mut draft.kind,
            &[
                (FeedbackKind::Feedback, "Feedback"),
                (FeedbackKind::Bug, "Bug"),
            ],
            &[],
            |_| None,
            TabsDirection::Horizontal,
        );
        ui.separator();
        show_fields(ui, draft, has_log, performance_bundle, commands);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let enabled = Enabled::when(!draft.message.trim().is_empty(), "Write a message first.")
                .and_when(
                    draft.has_valid_email(),
                    "Fix the email address, or leave it empty.",
                );
            if widgets::add_enabled(ui, enabled, Button::new("Send")).clicked() {
                commands.push(commands::feedback::Send {
                    draft: draft.clone(),
                });
                dialog.open = false;
            }
            if ui.button("Cancel").clicked() {
                dialog.open = false;
            }
        });
    });
    if response.should_close() {
        dialog.open = false;
    }
}

fn show_fields(
    ui: &mut Ui,
    draft: &mut Draft,
    has_log: bool,
    performance_bundle: Option<&PerformanceBundle>,
    commands: &mut CommandQueue,
) {
    let placeholder = match draft.kind {
        FeedbackKind::Feedback => "What would you like Coollab to do, or to do differently?",
        FeedbackKind::Bug => "What happened, and what were you doing?",
    };
    widgets::text_field(
        ui,
        egui::TextEdit::multiline(&mut draft.message)
            .desired_rows(5)
            .desired_width(f32::INFINITY),
        placeholder,
    );
    widgets::text_field(
        ui,
        egui::TextEdit::singleline(&mut draft.email).desired_width(f32::INFINITY),
        "Your email (optional) - only used about this report: a question, or telling you it is fixed",
    );
    if let Some(about) = &draft.about {
        ui.collapsing("About this error", |ui| {
            ui.label(RichText::new(about).monospace().small());
        });
    }
    match draft.kind {
        FeedbackKind::Feedback => {
            ui.label(RichText::new("Sent with it: the version of Coollab you use.").small());
        }
        FeedbackKind::Bug => {
            ui.checkbox(
                &mut draft.attach_project,
                "Attach my project (its graphs and tables - no images or videos)",
            );
            if let Some(bundle) = performance_bundle {
                // The log's format, to the minute.
                let started_at = bundle
                    .recording_started_at
                    .get(..16)
                    .unwrap_or(&bundle.recording_started_at);
                ui.horizontal(|ui| {
                    ui.checkbox(
                        &mut draft.attach_performance,
                        format!("Attach the performance report recorded at {started_at}"),
                    );
                    if ui.small_button("Open it").clicked() {
                        commands.push(commands::feedback::OpenPerformanceReport);
                    }
                });
            }
            let sent = if has_log {
                "Sent with it: this session's log, which starts with your system info (OS, CPU, GPU, RAM)."
            } else {
                "Sent with it: the version of Coollab you use. This session has no log file."
            };
            ui.label(RichText::new(sent).small());
            if has_log && ui.small_button("Show the log").clicked() {
                commands.push(commands::log::Reveal);
            }
        }
    }
    ui.hyperlink_to(
        RichText::new("What we receive, and what we do with it").small(),
        PRIVACY,
    );
}
