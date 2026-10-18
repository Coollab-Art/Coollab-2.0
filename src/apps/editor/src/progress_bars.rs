//! The jobs the user can see: every live task with `Visibility::ProgressBar`,
//! in a strip at the bottom of the window, with its progress and a cancel
//! button. The debug monitor shows every task; this shows the ones the user
//! asked for.

use crate::command::CommandQueue;
use crate::command::commands::tasks::Cancel;
use crate::widgets::{self, Enabled};
use std::time::Duration;
use tasks::{TaskInfo, Tasks, UserCancel, Visibility};

pub fn show_progress_bars(ui: &mut egui::Ui, tasks: &Tasks, commands: &mut CommandQueue) {
    let jobs: Vec<TaskInfo> = tasks
        .live_snapshot()
        .into_iter()
        .filter(|info| info.visibility == Visibility::ProgressBar)
        .collect();
    if jobs.is_empty() {
        return;
    }
    // Keeps the bars moving: progress changes between frames without any
    // input asking for one.
    ui.ctx().request_repaint_after(Duration::from_millis(100));
    egui::Panel::bottom("progress_bars").show(ui, |ui| {
        for job in &jobs {
            ui.horizontal(|ui| {
                ui.label(&job.name);
                let bar = match job.progress.total {
                    Some(total) => egui::ProgressBar::new(
                        (job.progress.done as f64 / total as f64).min(1.0) as f32,
                    ),
                    None => egui::ProgressBar::new(0.0).animate(true),
                };
                ui.add(bar.text(&job.progress.status).desired_width(200.0));
                cancel_button(ui, job, commands);
            });
        }
    });
}

/// Disabled, saying why, for a task that refuses a user's cancel.
pub fn cancel_button(ui: &mut egui::Ui, task: &TaskInfo, commands: &mut CommandQueue) {
    let response = match &task.user_cancel {
        UserCancel::Allowed => ui.small_button("Cancel"),
        UserCancel::Refused { why } => widgets::add_enabled(
            ui,
            Enabled::No {
                why: format!("{why}."),
            },
            egui::Button::new("Cancel").small(),
        ),
    };
    if response.clicked() {
        commands.push(Cancel { id: task.id.0 });
    }
}
