//! The toasts, stacked bottom-right: an error stays until dismissed, a
//! notice - something that went right, or that the user should know - fades.
//! An error points at where to fix it when it knows: hovering outlines the
//! UiNode, clicking selects it and brings it into view.
//!
//! Only the display: an error toast shows a report the error sink
//! (`errors/`) already recorded and logged, handed over each frame. Why
//! apart from the sink: `204-Error Reporting.md`.

use crate::command::{Command, CommandId, CommandQueue, commands};
use crate::command_button::command_button_with;
use crate::errors::{Report, highlight_nodes, show_error_body, show_location_link};
use crate::feedback::{Draft, FeedbackKind, UnsentReport, spawn_save_unsent};
use crate::widgets;
use egui::{Align2, Button, Response, RichText, Ui};
use std::hash::Hash;
use std::time::Duration;
use tasks::Tasks;
use utils::ErrorKind;

const WIDTH: f32 = 380.0;

#[derive(Default)]
pub struct Toasts {
    toasts: Vec<Toast>,
    /// The stack's size when last drawn: its area is anchored by it, so a
    /// change takes one more frame to land in place.
    drawn_size: Option<egui::Vec2>,
    /// Asked for a frame when a toast arrives: it can arrive after this
    /// frame's toasts were drawn, or while the app is idle.
    repaint: Option<egui::Context>,
}

impl Toasts {
    /// Drawn in `ctx`'s frames.
    pub fn new(ctx: &egui::Context) -> Self {
        Self {
            repaint: Some(ctx.clone()),
            ..Self::default()
        }
    }

    /// Something that went right, or that the user should know: fades on
    /// its own.
    pub fn notice(&mut self, text: impl Into<String>) {
        self.notice_with(text, Vec::new(), Lifetime::default());
    }

    /// A notice with links under its text, which stays as long as
    /// `lifetime` says: one the user acts on - a link to click, a number to
    /// copy - stays until closed.
    pub fn notice_with(&mut self, text: impl Into<String>, links: Vec<Link>, lifetime: Lifetime) {
        let text = text.into();
        tracing::info!(target: "coollab::notice", "{text}");
        self.push(Toast::Notice {
            text,
            links,
            lifetime,
            shown_at: None,
        });
    }

    /// The notices shown, oldest first.
    #[cfg(any(test, feature = "test-support"))]
    pub fn notices(&self) -> Vec<&str> {
        (self.toasts.iter())
            .filter_map(|toast| match toast {
                Toast::Notice { text, .. } => Some(text.as_str()),
                Toast::Error { .. } | Toast::Crash { .. } => None,
            })
            .collect()
    }

    /// An error the sink recorded: shown until dismissed.
    pub fn error(&mut self, report: Report) {
        self.push(Toast::error(report));
    }

    /// The last session ended without a clean exit: asks to report it.
    pub fn crash_prompt(&mut self) {
        self.push(Toast::Crash {
            bug_report: BugReportDraft::default(),
        });
    }

    fn push(&mut self, toast: Toast) {
        self.toasts.push(toast);
        if let Some(ctx) = &self.repaint {
            ctx.request_repaint();
        }
    }
}

/// How long a notice stays.
#[derive(Clone, Copy)]
pub enum Lifetime {
    UntilClosed,
    /// Counted from when it was shown, or the pointer last left it.
    Fades(Duration),
}

/// Long enough to read a line.
impl Default for Lifetime {
    fn default() -> Self {
        Self::Fades(Duration::from_secs(5))
    }
}

/// A link under a notice's text.
pub struct Link {
    pub label: &'static str,
    pub target: LinkTarget,
}

pub enum LinkTarget {
    Url(String),
    /// A button issuing a command, which closes the notice: see
    /// [`LinkTarget::command`].
    Command(CommandLinkButton),
}

/// Draws a command link's button, labelled, issuing its command when clicked.
type CommandLinkButton = Box<dyn Fn(&mut Ui, &mut CommandQueue, &'static str) -> Response + Send>;

impl LinkTarget {
    /// A button issuing `command`, greyed with why while it can't run
    /// (`command_button_with`).
    pub fn command<C: Command + CommandId + Hash + Clone + Send + 'static>(command: C) -> Self {
        Self::Command(Box::new(move |ui, commands, label| {
            command_button_with(ui, commands, Button::new(label), command.clone())
        }))
    }
}

enum Toast {
    Notice {
        text: String,
        links: Vec<Link>,
        lifetime: Lifetime,
        /// When it was first shown, or the pointer last left it.
        shown_at: Option<f64>,
    },
    Error {
        report: Report,
        /// `report.error.details()`, built once: shown every frame while
        /// "Details" is open.
        details: String,
        bug_report: BugReportDraft,
    },
    /// The last session crashed, which nothing reported yet.
    Crash { bug_report: BugReportDraft },
}

/// What the user fills in before reporting a bug.
struct BugReportDraft {
    message: String,
    attach_project: bool,
}

/// The project is attached unless the user says otherwise: a report
/// without it is often impossible to reproduce.
impl Default for BugReportDraft {
    fn default() -> Self {
        Self {
            message: String::new(),
            attach_project: true,
        }
    }
}

impl BugReportDraft {
    /// What `feedback.send` takes: a bug, with the session's log.
    fn to_draft(&self, about: String, crashed_session: bool) -> Draft {
        Draft {
            kind: FeedbackKind::Bug,
            message: self.message.clone(),
            attach_project: self.attach_project && !crashed_session,
            about: Some(about),
            crashed_session,
            ..Draft::default()
        }
    }
}

impl Toast {
    fn error(report: Report) -> Self {
        Self::Error {
            details: report.error.details(),
            report,
            bug_report: BugReportDraft::default(),
        }
    }
}

/// Draws every toast. Clicks become commands; saving a report that could
/// not be sent starts its file picker, through `tasks`.
pub fn show_toasts(ui: &mut Ui, toasts: &mut Toasts, commands: &mut CommandQueue, tasks: &Tasks) {
    if toasts.toasts.is_empty() {
        toasts.drawn_size = None;
        return;
    }
    let now = ui.input(|input| input.time);
    let mut dismissed = Vec::new();
    let area = egui::Area::new(egui::Id::unique("toasts"))
        .anchor(Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -12.0))
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            ui.set_max_width(WIDTH);
            for (index, toast) in toasts.toasts.iter_mut().enumerate() {
                // Each toast its own id scope, or two toasts' "Details"
                // headers would share one open state.
                let id = match toast {
                    Toast::Notice { .. } => egui::Id::unique(("notice", index)),
                    Toast::Error { report, .. } => egui::Id::unique(("error", report.id)),
                    Toast::Crash { .. } => egui::Id::unique("crash"),
                };
                let dismiss = ui
                    .push_id(id, |ui| show_toast(ui, toast, now, commands, tasks))
                    .inner;
                if dismiss {
                    dismissed.push(index);
                }
                ui.add_space(6.0);
            }
        });
    // The area is anchored by last frame's size: a toast that arrived, went
    // or opened its details is drawn out of place until the next frame.
    let size = area.response.rect.size();
    if toasts.drawn_size != Some(size) {
        toasts.drawn_size = Some(size);
        ui.ctx().request_repaint();
    }
    for index in dismissed.into_iter().rev() {
        toasts.toasts.remove(index);
    }
}

/// One toast. Returns whether it goes: closed, acted on (a report sent, a
/// notice's command issued), or a notice that has faded.
fn show_toast(
    ui: &mut Ui,
    toast: &mut Toast,
    now: f64,
    commands: &mut CommandQueue,
    tasks: &Tasks,
) -> bool {
    let frame = egui::Frame::popup(ui.style()).fill(ui.visuals().extreme_bg_color);
    let shown = frame.show(ui, |ui| {
        ui.set_min_width(WIDTH);
        match toast {
            Toast::Notice { text, links, .. } => {
                ui.label(text.as_str());
                ui.horizontal_wrapped(|ui| {
                    let mut issued = false;
                    for link in links.iter() {
                        match &link.target {
                            LinkTarget::Url(url) => {
                                ui.hyperlink_to(link.label, url);
                            }
                            LinkTarget::Command(button) => {
                                issued |= button(ui, commands, link.label).clicked();
                            }
                        }
                    }
                    issued
                })
                .inner
            }
            Toast::Error {
                report,
                details,
                bug_report,
            } => show_error(ui, report, details, bug_report, commands, tasks),
            Toast::Crash { bug_report } => show_crash_prompt(ui, bug_report, commands),
        }
    });
    let (acted, response) = (shown.inner, shown.response);
    let closed = close_button(ui, response.rect).clicked();
    let gone = closed || acted;
    match toast {
        Toast::Error { report, .. } => {
            if response.contains_pointer() {
                highlight_nodes(ui.ctx(), report.nodes());
            }
            gone
        }
        Toast::Crash { .. } => {
            // Closed unsent: the user chose not to report it.
            if closed && !acted {
                commands.push(commands::feedback::DismissCrash);
            }
            gone
        }
        Toast::Notice {
            lifetime, shown_at, ..
        } => {
            let Lifetime::Fades(duration) = *lifetime else {
                return gone;
            };
            if response.contains_pointer() || shown_at.is_none() {
                *shown_at = Some(now);
            }
            let left_in_seconds = duration.as_secs_f64() - (now - shown_at.unwrap_or(now));
            if left_in_seconds < 0.0 {
                return true;
            }
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(left_in_seconds));
            gone
        }
    }
}

/// In the toast's top-right corner, for every toast: a notice need not be
/// waited out, an error is gone once read.
fn close_button(ui: &mut Ui, toast: egui::Rect) -> egui::Response {
    const SIZE: f32 = 18.0;
    let rect = egui::Rect::from_min_size(
        toast.right_top() + egui::vec2(-SIZE - 4.0, 4.0),
        egui::vec2(SIZE, SIZE),
    );
    let response = ui
        .put(rect, egui::Button::new("🗙").frame(false))
        .on_hover_text("Close");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Close"));
    response
}

/// One error's toast. Returns whether its report was sent.
fn show_error(
    ui: &mut Ui,
    report: &Report,
    details: &str,
    bug_report: &mut BugReportDraft,
    commands: &mut CommandQueue,
    tasks: &Tasks,
) -> bool {
    let error = &report.error;
    show_error_body(ui, error);
    show_location_link(ui, report, commands);
    let mut sent = false;
    match error.kind() {
        ErrorKind::Internal => {
            ui.separator();
            if show_report_block(ui, bug_report, true) {
                commands.push(commands::feedback::Send {
                    draft: bug_report.to_draft(details.to_owned(), false),
                });
                sent = true;
            }
        }
        // A feature we lack: asking for it is feedback, prefilled.
        ErrorKind::Unsupported => {
            if ui.link("Ask for it").clicked() {
                commands.push(commands::feedback::Open {
                    draft: Draft {
                        kind: FeedbackKind::Feedback,
                        about: Some(details.to_owned()),
                        ..Draft::default()
                    },
                });
            }
        }
        ErrorKind::User => {}
    }
    // A report that could not be sent: kept, for the user to send by hand.
    if let Some(UnsentReport(unsent)) = error.find::<UnsentReport>()
        && ui.button("Save the report as a .zip...").clicked()
    {
        // Refused only while quitting, when the window is already gone.
        let _ = spawn_save_unsent(tasks, unsent.clone());
    }
    ui.collapsing("Details", |ui| {
        ui.add(
            egui::TextEdit::multiline(&mut &*details)
                .code_editor()
                .desired_width(f32::INFINITY),
        );
        if ui.small_button("Copy").clicked() {
            ui.ctx().copy_text(details.to_owned());
        }
    });
    sent
}

/// The last session crashed: the same block as a bug's, sending that
/// session's log. Returns whether it was sent.
fn show_crash_prompt(
    ui: &mut Ui,
    bug_report: &mut BugReportDraft,
    commands: &mut CommandQueue,
) -> bool {
    ui.label(RichText::new(CRASH_HEADLINE).strong());
    ui.separator();
    // This session's project is not the one that crashed.
    let sent = show_report_block(ui, bug_report, false);
    if sent {
        commands.push(commands::feedback::Send {
            draft: crash_draft(bug_report),
        });
    }
    sent
}

const CRASH_HEADLINE: &str = "Coollab closed unexpectedly last time";

/// The crash prompt's report: about the crash, so it says something when the user adds nothing,
/// which the endpoint would refuse (report 2026-12-10-8b002623).
fn crash_draft(bug_report: &BugReportDraft) -> Draft {
    bug_report.to_draft(CRASH_HEADLINE.to_owned(), true)
}

/// "Please report this bug", what the user may add, and Send. Returns
/// whether Send was clicked.
fn show_report_block(ui: &mut Ui, bug_report: &mut BugReportDraft, offer_project: bool) -> bool {
    ui.label(RichText::new("🙏🙏🙏 Please report this bug 🙏🙏🙏").strong());
    ui.label("You just have to press the button. I actually do read these reports, and they help me fix the bugs and make Coollab better.");
    widgets::text_field(
        ui,
        egui::TextEdit::multiline(&mut bug_report.message)
            .desired_rows(2)
            .desired_width(f32::INFINITY),
        "What were you doing? (optional - skip it if you don't have time)",
    );
    if offer_project {
        ui.checkbox(
            &mut bug_report.attach_project,
            "Attach my project (its graphs and tables - no images or videos)",
        );
    }
    ui.button("Send the report").clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The user may send it without a word, which the endpoint refuses of a report about nothing.
    #[test]
    fn the_crash_prompt_s_report_is_sendable_without_a_message() {
        assert_eq!(crash_draft(&BugReportDraft::default()).refusal(), None);
    }
}
