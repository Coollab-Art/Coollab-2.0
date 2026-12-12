use crate::frame_times::{EditorFrameTimes, FrameTimesSummary};
use egui::Ui;
use std::sync::Arc;
use std::time::Duration;
use utils::DurationSummary;

/// Each phase's times, the task slices by kind, and the latest frames whose
/// work stood out.
pub fn show_profiler_frame_times(ui: &mut Ui, frame_times: &EditorFrameTimes) {
    const REFRESH_INTERVAL: Duration = Duration::from_millis(500);
    ui.ctx().request_repaint_after(REFRESH_INTERVAL);
    // Thousands of frames sorted per phase: not every repaint.
    let id = ui.scope_id().with("profiler_frame_times_summary");
    let now = web_time::Instant::now();
    let cached: Option<(web_time::Instant, Arc<FrameTimesSummary>)> =
        ui.data(|data| data.get_temp(id));
    let summary = match cached {
        Some((at, summary)) if now.saturating_duration_since(at) < REFRESH_INTERVAL => summary,
        _ => {
            let summary = Arc::new(frame_times.summary(now));
            ui.data_mut(|data| data.insert_temp(id, (now, summary.clone())));
            summary
        }
    };
    let Some(work) = summary.work else {
        ui.label("No frame done yet.");
        return;
    };
    if let Some(interval) = summary.frame_interval {
        ui.label(format!(
            "{} frames over the last seconds, typically {:.0} fps; our own work typically {:.1} ms a frame.",
            summary.frames,
            1000.0 / interval.median_in_milliseconds,
            work.median_in_milliseconds
        ));
    }
    egui::ScrollArea::vertical().show(ui, |ui| {
        show_phases(ui, &summary);
        show_task_slices(ui, &summary);
        show_spikes(ui, &summary);
    });
}

fn show_phases(ui: &mut Ui, summary: &FrameTimesSummary) {
    ui.heading("Frame times");
    egui::Grid::new("profiler_frame_times_phases")
        .striped(true)
        .show(ui, |ui| {
            for heading in ["", "median (ms)", "p95 (ms)", "max (ms)"] {
                ui.strong(heading);
            }
            ui.end_row();
            let rows = [
                ("between frames", summary.frame_interval),
                ("our work", summary.work),
            ]
            .into_iter()
            .chain(
                summary
                    .phases
                    .iter()
                    .map(|phase| (<&str>::from(phase.phase), phase.times)),
            );
            for (name, times) in rows {
                ui.label(name);
                show_times(ui, times);
                ui.end_row();
            }
        });
}

fn show_task_slices(ui: &mut Ui, summary: &FrameTimesSummary) {
    ui.heading("Task slices on the UI thread");
    if summary.task_slices.is_empty() {
        ui.label("None.");
        return;
    }
    egui::Grid::new("profiler_frame_times_task_slices")
        .striped(true)
        .show(ui, |ui| {
            for heading in [
                "Kind",
                "slices",
                "total (ms)",
                "median (ms)",
                "p95 (ms)",
                "max (ms)",
            ] {
                ui.strong(heading);
            }
            ui.end_row();
            for kind in &summary.task_slices {
                ui.label(kind.kind);
                ui.label(kind.slices.to_string());
                ui.label(format!("{:.1}", kind.total_in_milliseconds));
                show_times(ui, kind.times);
                ui.end_row();
            }
        });
}

fn show_spikes(ui: &mut Ui, summary: &FrameTimesSummary) {
    ui.heading("Frames that stood out");
    if summary.spikes.is_empty() {
        ui.label("None.");
        return;
    }
    for spike in summary.spikes.iter().rev() {
        let phases: Vec<String> = spike
            .phases_in_milliseconds
            .iter()
            .filter(|(_, milliseconds)| *milliseconds >= 0.1)
            .map(|(phase, milliseconds)| format!("{} {milliseconds:.1}", <&str>::from(*phase)))
            .collect();
        let mut line = format!(
            "{:.0} s ago: {:.1} ms ({})",
            spike.seconds_ago,
            spike.work_in_milliseconds,
            phases.join(", ")
        );
        if let Some((kind, milliseconds)) = spike.slowest_task_slice_in_milliseconds {
            line += &format!(", slowest task slice: {kind} {milliseconds:.1} ms");
        }
        ui.label(line);
    }
}

fn show_times(ui: &mut Ui, times: Option<DurationSummary>) {
    match times {
        Some(times) => {
            for milliseconds in [
                times.median_in_milliseconds,
                times.p95_in_milliseconds,
                times.max_in_milliseconds,
            ] {
                ui.label(format!("{milliseconds:.2}"));
            }
        }
        None => {
            for _ in 0..3 {
                ui.label("-");
            }
        }
    }
}
