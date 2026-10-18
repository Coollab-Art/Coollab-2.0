//! The task monitor window: every task the registry knows, the invisible
//! ones included, with what to cancel, pause and reprioritize it by.

use crate::command::CommandQueue;
use crate::command::commands::tasks::{Pause, Resume, StartDummy};
use crate::command_button::command_button;
use crate::progress_bars::cancel_button;
use crate::sortable_table::{Sort, SortableColumn, SortableTable};
use egui::{Button, Color32, RichText, Ui};
use egui_extras::{Column, TableRow};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::time::Duration;
use tasks::{Kind, Lane, TaskId, TaskInfo, TaskState, Tasks};

const ID_COLUMN: usize = 0;

pub fn show_tasks_monitor(ui: &mut Ui, tasks: &Tasks, commands: &mut CommandQueue) {
    let show_finished_id = ui.id().with("show_finished");
    let show_slices_id = ui.id().with("show_slices");
    let mut show_finished = ui.data(|data| data.get_temp(show_finished_id).unwrap_or(true));
    let mut show_slices = ui.data(|data| data.get_temp(show_slices_id).unwrap_or(false));

    egui::Grid::new("lanes").show(ui, |ui| {
        for lane in Lane::ALL {
            ui.label(format!("{lane:?}"));
            ui.label(format!("{} queued", tasks.queued(lane)));
            ui.end_row();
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

    let columns = columns();
    let table = SortableTable::new(
        ui,
        "tasks",
        &columns,
        Sort {
            column: ID_COLUMN,
            descending: true,
        },
    );
    let rows = grouped_and_sorted(infos, |a, b| table.compare(a, b));
    // Wide enough that no cell wraps: a wrapped id or state is unreadable.
    ui.set_min_width(970.0);
    table.show(ui, &rows, 20.0, |row, info| {
        show_task_row(row, info, commands)
    });
}

fn columns() -> [SortableColumn<TaskInfo>; 9] {
    [
        SortableColumn {
            title: "Id",
            width: Column::exact(44.0),
            compare: Some(|a, b| a.id.cmp(&b.id)),
        },
        SortableColumn {
            title: "Task",
            width: Column::remainder().at_least(160.0).clip(true),
            compare: Some(|a, b| a.name.cmp(&b.name)),
        },
        SortableColumn {
            title: "Family",
            width: Column::exact(150.0),
            compare: Some(|a, b| a.effective_family.cmp(&b.effective_family)),
        },
        SortableColumn {
            title: "Lane",
            width: Column::exact(64.0),
            compare: Some(|a, b| a.lane.index().cmp(&b.lane.index())),
        },
        SortableColumn {
            title: "State",
            width: Column::exact(110.0),
            compare: Some(|a, b| state_rank(a).cmp(&state_rank(b))),
        },
        SortableColumn {
            title: "Progress",
            width: Column::exact(120.0),
            // Indeterminate last, whichever the direction.
            compare: Some(|a, b| match (progress_fraction(a), progress_fraction(b)) {
                (Some(a), Some(b)) => a.total_cmp(&b),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            }),
        },
        SortableColumn {
            title: "Age",
            width: Column::exact(80.0),
            compare: Some(|a, b| a.timing.age_ms.cmp(&b.timing.age_ms)),
        },
        // Next to the age, so a long-lived task that hardly works - a
        // periodic one, sleeping between runs - reads as such.
        SortableColumn {
            title: "Busy",
            width: Column::exact(70.0),
            compare: Some(|a, b| a.timing.busy_ms.cmp(&b.timing.busy_ms)),
        },
        SortableColumn {
            title: "",
            width: Column::exact(120.0),
            compare: None,
        },
    ]
}

/// Each task followed by its slices, the tasks sorted by `compare` and the
/// slices of each task too, so sorting never pulls a slice away from its
/// task. A slice whose task is not listed stands on its own.
fn grouped_and_sorted(
    infos: Vec<TaskInfo>,
    compare: impl Fn(&TaskInfo, &TaskInfo) -> Ordering,
) -> Vec<TaskInfo> {
    let listed: Vec<TaskId> = infos.iter().map(|info| info.id).collect();
    let mut slices_of: HashMap<TaskId, Vec<TaskInfo>> = HashMap::new();
    let mut heads = Vec::new();
    for info in infos {
        match info.parent {
            Some(parent) if info.kind == Kind::Slice && listed.contains(&parent) => {
                slices_of.entry(parent).or_default().push(info);
            }
            _ => heads.push(info),
        }
    }
    heads.sort_by(&compare);
    let mut rows = Vec::new();
    for head in heads {
        let mut slices = slices_of.remove(&head.id).unwrap_or_default();
        slices.sort_by(&compare);
        rows.push(head);
        rows.extend(slices);
    }
    rows
}

/// In the order a task lives through them, a paused task right after a
/// queued one.
fn state_rank(info: &TaskInfo) -> u8 {
    match info.state {
        TaskState::Queued if info.paused => 2,
        TaskState::Queued if info.ready_in_ms.is_some() => 1,
        TaskState::Queued => 0,
        TaskState::Running => 3,
        TaskState::Waiting => 4,
        TaskState::Done => 5,
        TaskState::Failed => 6,
        TaskState::Cancelled => 7,
    }
}

fn progress_fraction(info: &TaskInfo) -> Option<f64> {
    info.progress
        .total
        .map(|total| (info.progress.done as f64 / total as f64).min(1.0))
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
        if let Some(error) = info.error.as_ref().map(ToString::to_string) {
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
            TaskState::Failed => ("Failed".to_owned(), Color32::from_rgb(0xff, 0x80, 0x40)),
            TaskState::Cancelled => ("Cancelled".to_owned(), Color32::GRAY),
            TaskState::Done => ("Done".to_owned(), Color32::from_rgb(0x80, 0xd0, 0x80)),
            TaskState::Queued if info.paused => ("Paused".to_owned(), Color32::YELLOW),
            TaskState::Queued => match info.ready_in_ms {
                Some(ready_in_ms) => (
                    format!("Sleeping ({:.1} s)", ready_in_ms as f64 / 1000.0),
                    Color32::GRAY,
                ),
                None => ("Queued".to_owned(), Color32::LIGHT_GRAY),
            },
            TaskState::Running => ("Running".to_owned(), Color32::WHITE),
            TaskState::Waiting => ("Waiting".to_owned(), Color32::LIGHT_BLUE),
        };
        ui.label(RichText::new(text).color(color));
    });
    row.col(|ui| match progress_fraction(info) {
        Some(fraction) => {
            ui.add(
                egui::ProgressBar::new(fraction as f32)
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
        ui.label(format!("{} ms", info.timing.busy_ms));
    });
    row.col(|ui| {
        if info.state.is_terminal() {
            return;
        }
        ui.horizontal(|ui| {
            cancel_button(ui, info, commands);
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
