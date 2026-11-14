use crate::document::Document;
use crate::preview_profile::PreviewProfile;
use crate::sortable_table::{Sort, SortableColumn, SortableTable};
use egui::Ui;
use egui_extras::Column;
use runtime::operations::AuthoredId;
use runtime::{OpOutcome, OpStatistics, PullKind};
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

/// Its step's ops, then its render's.
pub fn show_profiler_op_profile(ui: &mut Ui, profile: &PreviewProfile, document: &Document) {
    ui.ctx().request_repaint_after(Duration::from_millis(500));
    let mut rows = rows(profile, document);
    if rows.is_empty() {
        ui.label("No frame profiled yet.");
        return;
    }
    let columns = columns();
    let cpu_median = columns
        .iter()
        .position(|column| column.title == CPU_MEDIAN)
        .unwrap_or(0);
    let table = SortableTable::new(
        ui,
        "profiler_op_profile",
        &columns,
        Sort {
            column: cpu_median,
            descending: true,
        },
    );
    rows.sort_by(|a, b| table.compare(a, b));
    ui.set_min_width(900.0);
    table.show(ui, &rows, 18.0, |table_row, row| {
        let format_milliseconds =
            |statistics: Option<OpStatistics>, pick: fn(&OpStatistics) -> Duration| {
                statistics.map_or(String::new(), |statistics| {
                    format!("{:.3}", pick(&statistics).as_secs_f64() * 1000.0)
                })
            };
        let cells = [
            <&str>::from(row.pull).to_owned(),
            row.node.clone(),
            row.kind.to_owned(),
            <&str>::from(row.outcome).to_owned(),
            format_milliseconds(row.cpu, |statistics| statistics.median),
            format_milliseconds(row.cpu, |statistics| statistics.p95),
            format_milliseconds(row.cpu, |statistics| statistics.max),
            format_milliseconds(row.gpu, |statistics| statistics.median),
            format_milliseconds(row.gpu, |statistics| statistics.p95),
            format_milliseconds(row.gpu, |statistics| statistics.max),
        ];
        for cell in cells {
            table_row.col(|ui| {
                ui.label(cell);
            });
        }
    });
}

fn rows(profile: &PreviewProfile, document: &Document) -> Vec<Row> {
    let profiler = profile.profiler();
    let names: HashMap<AuthoredId, String> = document
        .nodes()
        .map(|(id, node)| {
            (
                id.authored_id(),
                node.payload.name(document.callable_scenes()),
            )
        })
        .collect();
    [PullKind::Step, PullKind::Render]
        .into_iter()
        .filter_map(|pull| Some((pull, profiler.latest(pull)?)))
        .flat_map(|(pull, frame)| frame.samples.iter().map(move |sample| (pull, sample)))
        .map(|(pull, sample)| Row {
            pull,
            kind: sample.kind.into(),
            outcome: sample.outcome,
            node: sample
                .placed_by
                .and_then(|node| names.get(&node).cloned())
                .unwrap_or_default(),
            cpu: profiler.cpu_statistics(&sample.id),
            gpu: profiler.gpu_statistics(&sample.id),
        })
        .collect()
}

const CPU_MEDIAN: &str = "CPU median (ms)";

fn columns() -> Vec<SortableColumn<Row>> {
    let column = |title, compare: fn(&Row, &Row) -> Ordering| SortableColumn {
        title,
        width: Column::auto().at_least(60.0),
        compare: Some(compare),
    };
    vec![
        column("Pull", |a, b| a.pull.cmp(&b.pull)),
        column("Node", |a, b| a.node.cmp(&b.node)),
        column("Kind", |a, b| a.kind.cmp(b.kind)),
        column("Outcome", |a, b| {
            <&str>::from(a.outcome).cmp(<&str>::from(b.outcome))
        }),
        column(CPU_MEDIAN, |a, b| {
            statistic(a.cpu, |statistics| statistics.median)
                .cmp(&statistic(b.cpu, |statistics| statistics.median))
        }),
        column("CPU p95 (ms)", |a, b| {
            statistic(a.cpu, |statistics| statistics.p95)
                .cmp(&statistic(b.cpu, |statistics| statistics.p95))
        }),
        column("CPU max (ms)", |a, b| {
            statistic(a.cpu, |statistics| statistics.max)
                .cmp(&statistic(b.cpu, |statistics| statistics.max))
        }),
        column("GPU median (ms)", |a, b| {
            statistic(a.gpu, |statistics| statistics.median)
                .cmp(&statistic(b.gpu, |statistics| statistics.median))
        }),
        column("GPU p95 (ms)", |a, b| {
            statistic(a.gpu, |statistics| statistics.p95)
                .cmp(&statistic(b.gpu, |statistics| statistics.p95))
        }),
        column("GPU max (ms)", |a, b| {
            statistic(a.gpu, |statistics| statistics.max)
                .cmp(&statistic(b.gpu, |statistics| statistics.max))
        }),
    ]
}

/// The statistic `pick` takes, zero for an op without times.
fn statistic(statistics: Option<OpStatistics>, pick: fn(&OpStatistics) -> Duration) -> Duration {
    statistics.map_or(Duration::ZERO, |statistics| pick(&statistics))
}
