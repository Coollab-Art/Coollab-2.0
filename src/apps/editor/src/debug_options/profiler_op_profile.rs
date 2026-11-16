use crate::document::Document;
use crate::preview_profile::{OpRow, PreviewProfile};
use crate::sortable_table::{Sort, SortableColumn, SortableTable};
use egui::Ui;
use egui_extras::Column;
use runtime::{OpOutcome, OpStatistics, PullKind, PullOutcome};
use std::cmp::Ordering;
use std::time::Duration;
use utils::in_milliseconds;

/// One op of the preview's last frame, with its recent times.
struct Row {
    pull: PullKind,
    kind: &'static str,
    outcome: OpOutcome,
    node: String,
    /// In [`STATISTIC_COLUMNS`]' order.
    statistics: [Option<Duration>; STATISTIC_COLUMNS.len()],
}

/// A time shown: which run (CPU or GPU), and which statistic of them.
struct StatisticColumn {
    title: &'static str,
    run: Run,
    pick: fn(&OpStatistics) -> Duration,
}

const STATISTIC_COLUMNS: [StatisticColumn; 6] = {
    const fn column(
        title: &'static str,
        run: Run,
        pick: fn(&OpStatistics) -> Duration,
    ) -> StatisticColumn {
        StatisticColumn { title, run, pick }
    }
    [
        column("CPU median (ms)", Run::Cpu, |statistics| statistics.median),
        column("CPU p95 (ms)", Run::Cpu, |statistics| statistics.p95),
        column("CPU max (ms)", Run::Cpu, |statistics| statistics.max),
        column("GPU median (ms)", Run::Gpu, |statistics| statistics.median),
        column("GPU p95 (ms)", Run::Gpu, |statistics| statistics.p95),
        column("GPU max (ms)", Run::Gpu, |statistics| statistics.max),
    ]
};

#[derive(Clone, Copy)]
enum Run {
    Cpu,
    Gpu,
}

/// The columns before the statistics.
const LEADING_COLUMNS: usize = 4;
/// The CPU median: what an op costs the frame, wherever it runs.
const DEFAULT_SORT_COLUMN: usize = LEADING_COLUMNS;

pub fn show_profiler_op_profile(ui: &mut Ui, profile: &PreviewProfile, document: &Document) {
    ui.ctx().request_repaint_after(Duration::from_millis(500));
    let Some(frame) = profile.last_frame(document) else {
        ui.label("No frame profiled yet.");
        return;
    };
    match frame.outcome {
        PullOutcome::Reused => {
            ui.label("Nothing ran in the last frame: the preview did not change.");
            return;
        }
        PullOutcome::Failed => {
            ui.label("The last frame failed (its error says why). What ran before it:");
        }
        PullOutcome::Ran => {}
    }
    if !frame.reused_nodes.is_empty() {
        let names = frame.reused_nodes.into_iter().map(|(_, name)| name);
        ui.label(format!(
            "Unchanged, so nothing ran in them: {}",
            names.collect::<Vec<_>>().join(", ")
        ));
    }
    let mut rows: Vec<Row> = frame.rows.into_iter().map(table_row).collect();
    let columns = columns();
    let table = SortableTable::new(
        ui,
        "profiler_op_profile",
        &columns,
        Sort {
            column: DEFAULT_SORT_COLUMN,
            descending: true,
        },
    );
    rows.sort_by(|a, b| table.compare(a, b));
    ui.set_min_width(900.0);
    table.show(ui, &rows, 18.0, |table_row, row| {
        let leading = [
            <&str>::from(row.pull).to_owned(),
            row.node.clone(),
            row.kind.to_owned(),
            <&str>::from(row.outcome).to_owned(),
        ];
        let statistics = row.statistics.map(|statistic| {
            statistic.map_or(String::new(), |time| {
                format!("{:.3}", in_milliseconds(time))
            })
        });
        for cell in leading.into_iter().chain(statistics) {
            table_row.col(|ui| {
                ui.label(cell);
            });
        }
    });
}

fn table_row(op: OpRow<'_>) -> Row {
    Row {
        pull: op.pull,
        kind: op.sample.kind.into(),
        outcome: op.sample.outcome,
        node: op.node.map(|(_, name)| name).unwrap_or_default(),
        statistics: STATISTIC_COLUMNS.map(|column| {
            match column.run {
                Run::Cpu => op.cpu,
                Run::Gpu => op.gpu,
            }
            .map(|statistics| (column.pick)(&statistics))
        }),
    }
}

fn columns() -> Vec<SortableColumn<Row>> {
    let column = |title, compare: fn(&Row, &Row) -> Ordering| SortableColumn {
        title,
        width: Column::auto().at_least(60.0),
        compare: Some(compare),
    };
    let leading = [
        column("Pull", |a, b| a.pull.cmp(&b.pull)),
        column("Node", |a, b| a.node.cmp(&b.node)),
        column("Kind", |a, b| a.kind.cmp(b.kind)),
        column("Outcome", |a, b| {
            <&str>::from(a.outcome).cmp(<&str>::from(b.outcome))
        }),
    ];
    debug_assert_eq!(leading.len(), LEADING_COLUMNS);
    // An op without times sorts as zero.
    let statistic_comparers: [fn(&Row, &Row) -> Ordering; STATISTIC_COLUMNS.len()] = [
        by_statistic::<0>,
        by_statistic::<1>,
        by_statistic::<2>,
        by_statistic::<3>,
        by_statistic::<4>,
        by_statistic::<5>,
    ];
    leading
        .into_iter()
        .chain(
            STATISTIC_COLUMNS
                .iter()
                .zip(statistic_comparers)
                .map(|(statistic, compare)| column(statistic.title, compare)),
        )
        .collect()
}

fn by_statistic<const INDEX: usize>(a: &Row, b: &Row) -> Ordering {
    a.statistics[INDEX]
        .unwrap_or_default()
        .cmp(&b.statistics[INDEX].unwrap_or_default())
}
