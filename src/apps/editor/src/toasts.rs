//! The toasts, stacked bottom-right: an error stays until dismissed, a
//! notice - something that went right, or that the user should know - fades.
//! An error points at where to fix it when it knows: hovering outlines the
//! node, clicking selects it and brings it into view.
//!
//! Only the display: an error toast shows a report the error sink
//! (`errors/`) already recorded and logged, handed over each frame. Why
//! apart from the sink: `204-Error Reporting.md`.

use crate::command::CommandQueue;
use crate::errors::{Report, highlight_node, show_error_body, show_location_link};
use crate::widgets;
use egui::{Align2, RichText, Ui};
use utils::ErrorKind;

/// How long a notice stays, counted again from the pointer leaving it.
const NOTICE_SECONDS: f64 = 5.0;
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
        let text = text.into();
        tracing::info!(target: "coollab::notice", "{text}");
        self.push(Toast::notice(text));
    }

    /// An error the sink recorded: shown until dismissed.
    pub fn error(&mut self, report: Report) {
        self.push(Toast::error(report));
    }

    fn push(&mut self, toast: Toast) {
        self.toasts.push(toast);
        if let Some(ctx) = &self.repaint {
            ctx.request_repaint();
        }
    }
}

enum Toast {
    Notice {
        text: String,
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
}

/// What the user fills in before reporting a bug.
struct BugReportDraft {
    message: String,
    attach_project: bool,
}

/// The project is attached unless the user says otherwise: a report
/// without it is often impossible to reproduce.
#[allow(clippy::derivable_impls)]
impl Default for BugReportDraft {
    fn default() -> Self {
        Self {
            message: String::new(),
            attach_project: true,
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

    fn notice(text: String) -> Self {
        Self::Notice {
            text,
            shown_at: None,
        }
    }
}

/// Draws every toast. Clicks become commands.
pub fn show_toasts(ui: &mut Ui, toasts: &mut Toasts, commands: &mut CommandQueue) {
    if toasts.toasts.is_empty() {
        toasts.drawn_size = None;
        return;
    }
    let now = ui.input(|input| input.time);
    let mut dismissed = Vec::new();
    let area = egui::Area::new(egui::Id::new("toasts"))
        .anchor(Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -12.0))
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            ui.set_max_width(WIDTH);
            for (index, toast) in toasts.toasts.iter_mut().enumerate() {
                // Each toast its own id scope, or two toasts' "Details"
                // headers would share one open state.
                let id = match toast {
                    Toast::Notice { .. } => egui::Id::new(("notice", index)),
                    Toast::Error { report, .. } => egui::Id::new(("error", report.id)),
                };
                let dismiss = ui
                    .push_id(id, |ui| show_toast(ui, toast, now, commands))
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

/// One toast. Returns whether it goes: closed, or a notice that has faded.
fn show_toast(ui: &mut Ui, toast: &mut Toast, now: f64, commands: &mut CommandQueue) -> bool {
    let frame = egui::Frame::popup(ui.style()).fill(ui.visuals().extreme_bg_color);
    let response = frame
        .show(ui, |ui| {
            ui.set_min_width(WIDTH);
            match toast {
                Toast::Notice { text, .. } => {
                    ui.label(text.as_str());
                }
                Toast::Error {
                    report,
                    details,
                    bug_report,
                } => show_error(ui, report, details, bug_report, commands),
            }
        })
        .response;
    let closed = close_button(ui, response.rect).clicked();
    match toast {
        Toast::Error { report, .. } => {
            if let Some(node) = report.node()
                && response.contains_pointer()
            {
                highlight_node(ui.ctx(), node);
            }
            closed
        }
        Toast::Notice { shown_at, .. } => {
            if response.contains_pointer() || shown_at.is_none() {
                *shown_at = Some(now);
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
            closed || now - shown_at.unwrap_or(now) > NOTICE_SECONDS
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
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Close"));
    response
}

/// One error's toast.
fn show_error(
    ui: &mut Ui,
    report: &Report,
    details: &str,
    bug_report: &mut BugReportDraft,
    commands: &mut CommandQueue,
) {
    let error = &report.error;
    show_error_body(ui, error);
    show_location_link(ui, report, commands);
    if error.kind() == ErrorKind::Internal {
        ui.separator();
        ui.label(RichText::new("🙏🙏🙏 Please report this bug 🙏🙏🙏").strong());
        ui.label("You just have to press the button. I actually do read these reports, and they help me fix the bugs and make Coollab better.");
        widgets::text_field(
            ui,
            egui::TextEdit::multiline(&mut bug_report.message)
                .desired_rows(2)
                .desired_width(f32::INFINITY),
            "What were you doing? (optional - skip it if you don't have time)",
        );
        ui.checkbox(
            &mut bug_report.attach_project,
            "Attach my project (the node graph only - no images or videos)",
        );
        // TODO(Editor) the Send button, once the feedback endpoint exists
        // (see [[Bug Report]]). Until then the details can be copied.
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
}
