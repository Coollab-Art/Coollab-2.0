//! The task monitor window: every task the registry knows, the invisible
//! ones included, with what to cancel, pause and reprioritize it by.

use crate::command::CommandQueue;
use crate::command::commands::tasks::{Pause, Resume, StartDummy};
use crate::command_button::command_button;
use crate::progress_bars::cancel_button;
use crate::sortable_table::{Sort, SortableColumn, SortableTable};
use egui::{Button, Color32, RichText, Ui};
use egui_extras::Column;
use std::cmp::Ordering;
use std::time::Duration;
use tasks::{DurationSummary, Lane, SliceInfo, SliceState, TaskInfo, TaskState, Tasks};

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
    egui::CollapsingHeader::new("Statistics by kind").show(ui, |ui| show_statistics(ui, tasks));
    ui.separator();

    let mut infos: Vec<TaskInfo> = if show_finished {
        tasks.snapshot()
    } else {
        tasks.live_snapshot()
    };
    if infos.is_empty() {
        ui.label("No tasks.");
        return;
    }
    // Keeps progress moving while something runs. A queued task starting on
    // a worker asks for no frame, but its end does (the tasks' wake hook).
    if infos
        .iter()
        .any(|info| matches!(info.state, TaskState::Running | TaskState::Waiting))
    {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }

    let (sortable, cells): (Vec<_>, Vec<_>) = columns()
        .into_iter()
        .map(|column| (column.sortable, column.cell))
        .unzip();
    let table = SortableTable::new(
        ui,
        "tasks",
        &sortable,
        Sort {
            column: ID_COLUMN,
            descending: true,
        },
    );
    infos.sort_by(|a, b| table.compare(a, b));
    // Each task followed by its slices, in the order it started them, so
    // sorting never pulls a slice away from its task.
    let rows: Vec<Row> = infos
        .iter()
        .flat_map(|info| {
            let slices = info.slices.iter().filter(|_| show_slices).map(Row::Slice);
            std::iter::once(Row::Task(info)).chain(slices)
        })
        .collect();
    // Wide enough that no cell wraps: a wrapped id or state is unreadable.
    ui.set_min_width(970.0);
    table.show(ui, &rows, 20.0, |table_row, row| {
        for cell in &cells {
            table_row.col(|ui| cell(ui, *row, commands));
        }
    });
}

#[derive(Clone, Copy)]
enum Row<'a> {
    Task(&'a TaskInfo),
    Slice(&'a SliceInfo),
}

/// A column, and how it draws a task's cell and a slice's: one definition,
/// so a slice row cannot fall out of line with the header. A slice runs as
/// its task says (family, pause and cancel are its task's), so most of its
/// cells are empty.
struct MonitorColumn {
    sortable: SortableColumn<TaskInfo>,
    cell: fn(&mut Ui, Row<'_>, &mut CommandQueue),
}

const QUEUED: Color32 = Color32::LIGHT_GRAY;
const RUNNING: Color32 = Color32::WHITE;

fn columns() -> [MonitorColumn; 9] {
    [
        MonitorColumn {
            sortable: SortableColumn {
                title: "Id",
                width: Column::exact(44.0),
                compare: Some(|a, b| a.id.cmp(&b.id)),
            },
            cell: |ui, row, _| {
                if let Row::Task(info) = row {
                    ui.label(info.id.to_string());
                }
            },
        },
        MonitorColumn {
            sortable: SortableColumn {
                title: "Task",
                width: Column::remainder().at_least(160.0).clip(true),
                compare: Some(|a, b| a.name.cmp(&b.name)),
            },
            cell: |ui, row, _| match row {
                Row::Task(info) => {
                    let response = ui.label(&info.name).on_hover_text(&info.details);
                    if let Some(error) = info.error.as_ref().map(ToString::to_string) {
                        response.on_hover_text(error);
                    }
                }
                Row::Slice(slice) => {
                    ui.label(format!("  - slice {}", slice.number));
                }
            },
        },
        MonitorColumn {
            sortable: SortableColumn {
                title: "Family",
                width: Column::exact(150.0),
                compare: Some(|a, b| a.effective_family.cmp(&b.effective_family)),
            },
            cell: |ui, row, _| {
                if let Row::Task(info) = row {
                    let label = if info.effective_family == info.family {
                        format!("{:?}", info.family)
                    } else {
                        format!("{:?} (as {:?})", info.family, info.effective_family)
                    };
                    ui.label(label).on_hover_text(
                        "Declared family, and the one it runs as when a more important task awaits it.",
                    );
                }
            },
        },
        MonitorColumn {
            sortable: SortableColumn {
                title: "Lane",
                width: Column::exact(64.0),
                compare: Some(|a, b| a.lane.index().cmp(&b.lane.index())),
            },
            cell: |ui, row, _| {
                let lane = match row {
                    Row::Task(info) => info.lane,
                    Row::Slice(slice) => slice.lane,
                };
                ui.label(format!("{lane:?}"));
            },
        },
        MonitorColumn {
            sortable: SortableColumn {
                title: "State",
                width: Column::exact(110.0),
                compare: Some(|a, b| state_rank(a).cmp(&state_rank(b))),
            },
            cell: |ui, row, _| {
                let (text, color) = match row {
                    Row::Task(info) => task_state_label(info),
                    Row::Slice(slice) => match slice.state {
                        SliceState::Queued => ("Queued".to_owned(), QUEUED),
                        SliceState::Running { .. } => ("Running".to_owned(), RUNNING),
                    },
                };
                ui.label(RichText::new(text).color(color));
            },
        },
        MonitorColumn {
            sortable: SortableColumn {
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
            cell: |ui, row, _| {
                let Row::Task(info) = row else {
                    return;
                };
                match progress_fraction(info) {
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
                }
            },
        },
        MonitorColumn {
            sortable: SortableColumn {
                title: "Age",
                width: Column::exact(80.0),
                compare: Some(|a, b| a.timing.age_ms.cmp(&b.timing.age_ms)),
            },
            cell: |ui, row, _| match row {
                Row::Task(info) => {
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
                }
                Row::Slice(slice) => {
                    let response = ui.label(format!("{} ms", slice.age_ms));
                    if let SliceState::Running { waited_for_lane_ms } = slice.state {
                        response
                            .on_hover_text(format!("waited {waited_for_lane_ms} ms for its lane"));
                    }
                }
            },
        },
        // Next to the age, so a long-lived task that hardly works - a
        // periodic one, sleeping between runs - reads as such.
        MonitorColumn {
            sortable: SortableColumn {
                title: "Busy",
                width: Column::exact(70.0),
                compare: Some(|a, b| a.timing.busy_ms.cmp(&b.timing.busy_ms)),
            },
            cell: |ui, row, _| {
                if let Row::Task(info) = row {
                    ui.label(format!("{} ms", info.timing.busy_ms));
                }
            },
        },
        MonitorColumn {
            sortable: SortableColumn {
                title: "",
                width: Column::exact(120.0),
                compare: None,
            },
            cell: |ui, row, commands| {
                let Row::Task(info) = row else {
                    return;
                };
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
            },
        },
    ]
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

fn task_state_label(info: &TaskInfo) -> (String, Color32) {
    match info.state {
        TaskState::Failed => ("Failed".to_owned(), Color32::from_rgb(0xff, 0x80, 0x40)),
        TaskState::Cancelled => ("Cancelled".to_owned(), Color32::GRAY),
        TaskState::Done => ("Done".to_owned(), Color32::from_rgb(0x80, 0xd0, 0x80)),
        TaskState::Queued if info.paused => ("Paused".to_owned(), Color32::YELLOW),
        TaskState::Queued => match info.ready_in_ms {
            Some(ready_in_ms) => (
                format!("Sleeping ({:.1} s)", ready_in_ms as f64 / 1000.0),
                Color32::GRAY,
            ),
            None => ("Queued".to_owned(), QUEUED),
        },
        TaskState::Running => ("Running".to_owned(), RUNNING),
        TaskState::Waiting => ("Waiting".to_owned(), Color32::LIGHT_BLUE),
    }
}

fn progress_fraction(info: &TaskInfo) -> Option<f64> {
    info.progress
        .total
        .map(|total| (info.progress.done as f64 / total as f64).min(1.0))
}

/// What each kind of task that ended took, as `tasks.statistics` answers it:
/// the median and 95th percentile of each, in milliseconds.
fn show_statistics(ui: &mut Ui, tasks: &Tasks) {
    let statistics = tasks.statistics();
    if statistics.is_empty() {
        ui.label("No task has ended yet.");
        return;
    }
    egui::Grid::new("task_statistics")
        .striped(true)
        .show(ui, |ui| {
            for heading in [
                "Kind",
                "Ended",
                "Cancelled",
                "Failed",
                "Waited for a lane (ms)",
                "Spawn to end (ms)",
                "Busy (ms)",
            ] {
                ui.strong(heading);
            }
            ui.end_row();
            let median_and_p95 = |summary: &DurationSummary| {
                format!(
                    "{:.1} / {:.1}",
                    summary.median_in_milliseconds, summary.p95_in_milliseconds
                )
            };
            for kind in &statistics {
                ui.label(&kind.kind);
                ui.label(kind.ended.to_string());
                ui.label(kind.cancelled.to_string());
                ui.label(kind.failed.to_string());
                ui.label(median_and_p95(&kind.waited_for_lane))
                    .on_hover_text("median / 95th percentile");
                ui.label(median_and_p95(&kind.latency))
                    .on_hover_text("median / 95th percentile");
                ui.label(median_and_p95(&kind.busy))
                    .on_hover_text("median / 95th percentile");
                ui.end_row();
            }
        });
}
