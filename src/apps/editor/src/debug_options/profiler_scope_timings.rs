use benchmark::{Recording, ScopeReport};
use std::time::Duration;

/// The window's own recording, as `profiler.read_scope_timings` answers the
/// commands': a row per scope and thread, the costliest first.
pub fn show_profiler_scope_timings(ui: &mut egui::Ui, recording: Option<&Recording>) {
    let Some(recording) = recording else {
        ui.label("This editor records no scopes: it has no log.");
        return;
    };
    // A recording moves while nothing else does: read it twice a second.
    ui.ctx().request_repaint_after(Duration::from_millis(500));
    let report = recording.snapshot();
    ui.label(format!(
        "Recording for {:.1} s, since this window opened. A scope's time includes the scopes nested in it.",
        report.recorded_in_seconds
    ));
    egui::ScrollArea::both().show(ui, |ui| show_table(ui, &report));
}

fn show_table(ui: &mut egui::Ui, report: &ScopeReport) {
    egui::Grid::new("profiler_scope_timings")
        .striped(true)
        .num_columns(7)
        .show(ui, |ui| {
            for heading in ["Scope", "Thread", "Count", "Total (ms)", "Median (ms)", "95th percentile (ms)", "Max (ms)"] {
                ui.strong(heading);
            }
            ui.end_row();
            for timing in &report.scopes {
                ui.label(&timing.scope);
                ui.label(&timing.thread);
                ui.label(timing.count.to_string());
                for milliseconds in [
                    timing.total_in_milliseconds,
                    timing.median_in_milliseconds,
                    timing.p95_in_milliseconds,
                    timing.max_in_milliseconds,
                ] {
                    ui.label(format!("{milliseconds:.3}"));
                }
                ui.end_row();
            }
        });
}
