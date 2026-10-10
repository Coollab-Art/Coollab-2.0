//! The jobs the user can see: every live task with `Visibility::ProgressBar`,
//! in a strip at the bottom of the window, with its progress and a cancel
//! button. The debug monitor shows every task; this shows the ones the user
//! asked for.

use crate::command::CommandQueue;
use crate::command::commands::tasks::Cancel;
use std::time::Duration;
use tasks::{TaskInfo, Tasks, Visibility};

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
                if ui.small_button("Cancel").clicked() {
                    commands.push(Cancel { id: job.id.0 });
                }
            });
        }
    });
}
