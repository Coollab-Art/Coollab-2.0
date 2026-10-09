//! The task monitor window: every task the registry knows, the invisible
//! ones included, with what to cancel, pause and reprioritize it by.

use crate::command::CommandQueue;
use crate::command::commands::tasks::{Cancel, Pause, Resume, StartDummy};
use crate::command_button::command_button;
use egui::{Button, Color32, RichText, Ui};
use egui_extras::{Column, TableBuilder, TableRow};
use std::time::Duration;
use tasks::{Kind, Lane, TaskInfo, TaskState, Tasks};

pub fn show_tasks_monitor(ui: &mut Ui, tasks: &Tasks, commands: &mut CommandQueue) {
    let show_finished_id = ui.id().with("show_finished");
    let show_slices_id = ui.id().with("show_slices");
    let mut show_finished = ui.data(|data| data.get_temp(show_finished_id).unwrap_or(true));
    let mut show_slices = ui.data(|data| data.get_temp(show_slices_id).unwrap_or(false));

    ui.horizontal(|ui| {
        for lane in Lane::ALL {
            ui.label(format!("{lane:?}: {} queued", tasks.queued(lane)));
        }
    });
    ui.horizontal(|ui| {
        command_button::<StartDummy>(ui, commands, Button::new("Start a dummy task"));
        ui.checkbox(&mut show_finished, "Finished");
        ui.checkbox(&mut show_slices, "Slices");
    });
    ui.data_mut(|data| {
        data.insert_temp(show_finished_id, show_finished);
        data.insert_temp(show_slices_id, show_slices);
    });
    ui.separator();

    let infos: Vec<TaskInfo> = tasks
        .snapshot()
        .into_iter()
        .filter(|info| show_finished || !info.state.is_terminal())
        .filter(|info| show_slices || info.kind == Kind::Task)
        .collect();
    if infos.is_empty() {
        ui.label("No tasks.");
        return;
    }
    // Keeps progress moving while something runs; a queued task cannot
    // change until a lane wakes it, which already asks for a frame.
    if infos
        .iter()
        .any(|info| matches!(info.state, TaskState::Running | TaskState::Waiting))
    {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }

    // Wide enough that no cell wraps: a wrapped id or state is unreadable.
    ui.set_min_width(860.0);
    TableBuilder::new(ui)
        .striped(true)
        .column(Column::exact(44.0))
        .column(Column::remainder().at_least(160.0).clip(true))
        .column(Column::exact(150.0))
        .column(Column::exact(64.0))
        .column(Column::exact(70.0))
        .column(Column::exact(120.0))
        .column(Column::exact(80.0))
        .column(Column::exact(120.0))
        .header(18.0, |mut header| {
            for title in [
                "Id", "Task", "Family", "Lane", "State", "Progress", "Age", "",
            ] {
                header.col(|ui| {
                    ui.strong(title);
                });
            }
        })
        .body(|mut body| {
            for info in &infos {
                body.row(20.0, |mut row| show_task_row(&mut row, info, commands));
            }
        });
}

fn show_task_row(row: &mut TableRow<'_, '_>, info: &TaskInfo, commands: &mut CommandQueue) {
    row.col(|ui| {
        ui.label(info.id.to_string());
    });
    row.col(|ui| {
        let name = if info.kind == Kind::Slice {
            format!("  - {}", info.details)
        } else {
            info.name.clone()
        };
        let response = ui.label(name).on_hover_text(&info.details);
        if let Some(error) = &info.error {
            response.on_hover_text(error);
        }
    });
    row.col(|ui| {
        let label = if info.effective_family == info.family {
            format!("{:?}", info.family)
        } else {
            format!("{:?} (as {:?})", info.family, info.effective_family)
        };
        ui.label(label).on_hover_text(
            "Declared family, and the one it runs as when a more important task awaits it.",
        );
    });
    row.col(|ui| {
        ui.label(format!("{:?}", info.lane));
    });
    row.col(|ui| {
        let (text, color) = match info.state {
            TaskState::Failed => ("Failed", Color32::from_rgb(0xff, 0x80, 0x40)),
            TaskState::Cancelled => ("Cancelled", Color32::GRAY),
            TaskState::Done => ("Done", Color32::from_rgb(0x80, 0xd0, 0x80)),
            TaskState::Queued if info.paused => ("Paused", Color32::YELLOW),
            TaskState::Queued => ("Queued", Color32::LIGHT_GRAY),
            TaskState::Running => ("Running", Color32::WHITE),
            TaskState::Waiting => ("Waiting", Color32::LIGHT_BLUE),
        };
        ui.label(RichText::new(text).color(color));
    });
    row.col(|ui| match info.progress.total {
        Some(total) => {
            let fraction = (info.progress.done as f64 / total as f64).min(1.0) as f32;
            ui.add(
                egui::ProgressBar::new(fraction)
                    .text(&info.progress.status)
                    .desired_width(110.0),
            );
        }
        None if info.progress.status.is_empty() => {}
        None => {
            ui.label(&info.progress.status);
        }
    });
    row.col(|ui| {
        let timing = &info.timing;
        // Built only while hovered.
        ui.label(format!("{} ms", timing.age_ms)).on_hover_ui(|ui| {
            ui.label(format!(
                "{} polls, busy {} ms, longest poll {} ms",
                timing.polls, timing.busy_ms, timing.longest_poll_ms
            ));
            if let Some(waited) = timing.waited_for_lane_ms {
                ui.label(format!("waited {waited} ms for a lane"));
            }
            if let Some(late) = timing.missed_deadline_by_ms {
                ui.label(format!("missed its deadline by {late} ms"));
            }
        });
    });
    row.col(|ui| {
        if info.state.is_terminal() {
            return;
        }
        ui.horizontal(|ui| {
            if ui.small_button("Cancel").clicked() {
                commands.push(Cancel { id: info.id.0 });
            }
            if info.paused {
                if ui.small_button("Resume").clicked() {
                    commands.push(Resume { id: info.id.0 });
                }
            } else if ui.small_button("Pause").clicked() {
                commands.push(Pause { id: info.id.0 });
            }
        });
    });
}
