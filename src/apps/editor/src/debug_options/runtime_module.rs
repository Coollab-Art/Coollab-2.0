use crate::document::Document;
use crate::preview_profile::PreviewProfile;
use crate::sortable_table::{Sort, SortableColumn, SortableTable};
use egui::Ui;
use egui_extras::Column;
use runtime::operations::AuthoredId;
use runtime::{OpOutcome, OpSample, OpStatistics, PullKind};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::time::Duration;

/// One op of the preview's last frame, with its recent times.
struct Row {
    pull: PullKind,
    kind: &'static str,
    outcome: OpOutcome,
    node: String,
    cpu: Option<OpStatistics>,
    gpu: Option<OpStatistics>,
}

/// Every op of the preview's last frame - its step, then its render - with
/// what became of it and its recent times: the node it serves, its kind,
/// executed or served from the cache, and the median, 95th percentile and
/// max of its own CPU and GPU time.
pub fn show_runtime_module(ui: &mut Ui, profile: &PreviewProfile, document: &Document) {
    ui.ctx().request_repaint_after(Duration::from_millis(500));
    let profiler = profile.ops();
    let names: HashMap<AuthoredId, String> = document
        .nodes()
        .map(|(id, node)| {
            (
                id.authored_id(),
                node.payload.name(document.callable_scenes()),
            )
        })
        .collect();
    let mut rows: Vec<Row> = [PullKind::Step, PullKind::Render]
        .into_iter()
        .filter_map(|pull| Some((pull, profiler.latest(pull)?)))
        .flat_map(|(pull, profile)| profile.samples.iter().map(move |sample| (pull, sample)))
        .map(|(pull, sample): (PullKind, &OpSample)| Row {
            pull,
            kind: sample.kind.into(),
            outcome: sample.outcome,
            node: sample
                .id
                .call_path
                .outermost_placed_by()
                .and_then(|node| names.get(&node).cloned())
                .unwrap_or_default(),
            cpu: profiler.cpu_statistics(&sample.id),
            gpu: profiler.gpu_statistics(&sample.id),
        })
        .collect();
    if rows.is_empty() {
        ui.label("No frame profiled yet.");
        return;
    }
    let columns = columns();
    let table = SortableTable::new(
        ui,
        "runtime_module",
        &columns,
        Sort {
            column: CPU_MEDIAN_COLUMN,
            descending: true,
        },
    );
    rows.sort_by(|a, b| table.compare(a, b));
    ui.set_min_width(900.0);
    table.show(ui, &rows, 18.0, |table_row, row| {
        let milliseconds = |statistics: Option<OpStatistics>,
                            pick: fn(&OpStatistics) -> Duration| {
            statistics.map_or(String::new(), |statistics| {
                format!("{:.3}", pick(&statistics).as_secs_f64() * 1000.0)
            })
        };
        let cells = [
            format!("{:?}", row.pull),
            row.node.clone(),
            row.kind.to_owned(),
            outcome_name(row.outcome).to_owned(),
            milliseconds(row.cpu, |statistics| statistics.median),
            milliseconds(row.cpu, |statistics| statistics.p95),
            milliseconds(row.cpu, |statistics| statistics.max),
            milliseconds(row.gpu, |statistics| statistics.median),
            milliseconds(row.gpu, |statistics| statistics.p95),
            milliseconds(row.gpu, |statistics| statistics.max),
        ];
        for cell in cells {
            table_row.col(|ui| {
                ui.label(cell);
            });
        }
    });
}

const CPU_MEDIAN_COLUMN: usize = 4;

fn columns() -> Vec<SortableColumn<Row>> {
    let column = |title, compare: fn(&Row, &Row) -> Ordering| SortableColumn {
        title,
        width: Column::auto().at_least(60.0),
        compare: Some(compare),
    };
    vec![
        column("Pull", |a, b| {
            format!("{:?}", a.pull).cmp(&format!("{:?}", b.pull))
        }),
        column("Node", |a, b| a.node.cmp(&b.node)),
        column("Kind", |a, b| a.kind.cmp(b.kind)),
        column("Outcome", |a, b| {
            outcome_name(a.outcome).cmp(outcome_name(b.outcome))
        }),
        column("CPU median (ms)", |a, b| {
            stat(a.cpu, |s| s.median).cmp(&stat(b.cpu, |s| s.median))
        }),
        column("CPU p95 (ms)", |a, b| {
            stat(a.cpu, |s| s.p95).cmp(&stat(b.cpu, |s| s.p95))
        }),
        column("CPU max (ms)", |a, b| {
            stat(a.cpu, |s| s.max).cmp(&stat(b.cpu, |s| s.max))
        }),
        column("GPU median (ms)", |a, b| {
            stat(a.gpu, |s| s.median).cmp(&stat(b.gpu, |s| s.median))
        }),
        column("GPU p95 (ms)", |a, b| {
            stat(a.gpu, |s| s.p95).cmp(&stat(b.gpu, |s| s.p95))
        }),
        column("GPU max (ms)", |a, b| {
            stat(a.gpu, |s| s.max).cmp(&stat(b.gpu, |s| s.max))
        }),
    ]
}

fn stat(statistics: Option<OpStatistics>, pick: fn(&OpStatistics) -> Duration) -> Duration {
    statistics.map_or(Duration::ZERO, |statistics| pick(&statistics))
}

fn outcome_name(outcome: OpOutcome) -> &'static str {
    match outcome {
        OpOutcome::Executed => "executed",
        OpOutcome::CacheHit => "cache hit",
        OpOutcome::Pending => "loading",
        OpOutcome::Failed => "failed",
        OpOutcome::NotPulled => "not pulled",
    }
}
