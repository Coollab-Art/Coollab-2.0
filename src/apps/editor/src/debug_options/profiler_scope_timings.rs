use benchmark::ScopeReport;
use std::time::Duration;

/// The recording under way, as `profiler.scope_timings` answers it: a row per
/// scope and thread, the costliest first.
pub fn show_profiler_scope_timings(ui: &mut egui::Ui) {
    // A recording moves while nothing else does: read it twice a second.
    ui.ctx().request_repaint_after(Duration::from_millis(500));
    let Some(report) = crate::logging::scope_recorder().and_then(|recorder| recorder.snapshot())
    else {
        ui.label("No recording under way: this editor records no scopes (a test).");
        return;
    };
    ui.label(format!(
        "Recording for {:.1} s. A scope's time includes the scopes nested in it.",
        report.recorded_seconds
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
            for scope in &report.scopes {
                ui.label(&scope.scope);
                ui.label(&scope.thread);
                ui.label(scope.count.to_string());
                for milliseconds in [scope.total_ms, scope.median_ms, scope.p95_ms, scope.max_ms] {
                    ui.label(format!("{milliseconds:.3}"));
                }
                ui.end_row();
            }
        });
}
