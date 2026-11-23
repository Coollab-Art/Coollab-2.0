//! The suite's budgets (`budgets.toml`), group by group: the totals of its
//! tests' memory, verified by `--memory-only` in a debug build as CI runs it,
//! and of their timings, verified by an optimized `cargo bench
//! --verify-budgets` on the machine that recorded them (`src/tests/README.md`,
//! `234-Tests Benchmark.md`).

use super::Bench;
use crate::Result;
use benchmark::{
    BenchmarkReport, Budget, BudgetAction, BudgetKind, Clock, GroupBudgets, MEMORY_TOLERANCE,
    Measurement, Phase, Raises, TestMeasurements, read_report, record_budgets, spread_tolerance,
    verify_timings_reliable,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use utils::user_error;

pub(super) const BUDGETS_FILE: &str = "budgets.toml";

/// One budgeted metric: its name in `budgets.toml`, what a test's value of
/// it is, and how far above its budget a total may land.
struct Metric {
    name: &'static str,
    value: MetricValue,
}

enum MetricValue {
    /// A memory number, allowed this far above its budget, relative.
    Memory {
        of_test: fn(&TestMeasurements) -> f64,
        tolerance: f64,
    },
    /// A phase's median on a clock, allowed as far above as its samples
    /// spread (`spread_tolerance`).
    Median(Phase, Clock),
    /// A phase measured once per test: no spread to go by, so a fixed
    /// tolerance, relative.
    MeasuredOnce {
        phase: Phase,
        clock: Clock,
        tolerance: f64,
    },
}

fn metrics(kind: BudgetKind) -> Vec<Metric> {
    match kind {
        BudgetKind::Memory => vec![
            Metric {
                name: "heap_peak_bytes",
                value: MetricValue::Memory {
                    of_test: |test| test.memory.heap_peak_bytes as f64,
                    tolerance: MEMORY_TOLERANCE,
                },
            },
            Metric {
                name: "allocations_per_steady_frame",
                value: MetricValue::Memory {
                    of_test: |test| test.memory.allocations_per_steady_frame,
                    tolerance: MEMORY_TOLERANCE,
                },
            },
            Metric {
                name: "tracked_vram_peak_bytes",
                value: MetricValue::Memory {
                    of_test: |test| test.memory.tracked_vram_peak_bytes as f64,
                    // From the descriptors of what the store made: exact.
                    tolerance: 0.0,
                },
            },
        ],
        BudgetKind::Timings => vec![
            Metric {
                name: "cold_first_frame_cpu_in_milliseconds",
                value: MetricValue::MeasuredOnce {
                    phase: Phase::ColdFirstFrame,
                    clock: Clock::Cpu,
                    tolerance: 0.15,
                },
            },
            Metric {
                name: "cold_first_frame_gpu_in_milliseconds",
                value: MetricValue::MeasuredOnce {
                    phase: Phase::ColdFirstFrame,
                    clock: Clock::Gpu,
                    tolerance: 0.15,
                },
            },
            Metric {
                name: "warm_first_frame_cpu_in_milliseconds",
                value: MetricValue::Median(Phase::WarmFirstFrame, Clock::Cpu),
            },
            Metric {
                name: "warm_first_frame_gpu_in_milliseconds",
                value: MetricValue::Median(Phase::WarmFirstFrame, Clock::Gpu),
            },
            Metric {
                name: "steady_frame_cpu_in_milliseconds",
                value: MetricValue::Median(Phase::SteadyFrame, Clock::Cpu),
            },
            Metric {
                name: "steady_frame_gpu_in_milliseconds",
                value: MetricValue::Median(Phase::SteadyFrame, Clock::Gpu),
            },
        ],
    }
}

/// Each of `groups`' totals as budgets, each with the tolerance its noise
/// asks for: a group by the labels of its tests in `tests`.
pub(super) fn group_budgets(
    kind: BudgetKind,
    groups: &BTreeMap<String, BTreeSet<String>>,
    tests: &BTreeMap<String, TestMeasurements>,
) -> GroupBudgets {
    groups
        .iter()
        .map(|(group, labels)| {
            let tests: Vec<&TestMeasurements> =
                labels.iter().filter_map(|label| tests.get(label)).collect();
            (group.clone(), budgets_of(kind, &tests))
        })
        .collect()
}

/// Records the budgets of every group `saved_run` measured whole, without
/// measuring anything: what `--update-budgets --from` does.
pub(super) fn record_budgets_from(
    kind: BudgetKind,
    saved_run: &Path,
    raises: Raises,
) -> Result<()> {
    let report: BenchmarkReport = read_report(saved_run)?;
    if report.complete_groups.is_empty() {
        return Err(user_error!(
            "{} names no group all of whose tests ran",
            saved_run.display()
        )
        .fix("run the bench again with `--out`: a report written before budgets could be recorded from one names no group"));
    }
    if kind == BudgetKind::Timings {
        verify_timings_reliable(report.power, BudgetAction::Record)?;
    }
    record_budgets(
        Path::new(BUDGETS_FILE),
        &kind.section(&report.machine, report.build_profile),
        &group_budgets(kind, &report.complete_groups, &report.tests),
        raises,
    )
}

/// Each metric of `kind` totalled over `tests`. A GPU one only when every
/// test was timed on the GPU: a device without timestamps budgets none.
fn budgets_of(kind: BudgetKind, tests: &[&TestMeasurements]) -> BTreeMap<String, Budget> {
    metrics(kind)
        .into_iter()
        .filter_map(|metric| {
            // Every test's measurement of `phase` on `clock`, or none.
            let measured = |phase: Phase, clock: Clock| -> Option<Vec<&Measurement>> {
                tests.iter().map(|test| test.phase(phase, clock)).collect()
            };
            let median_total = |measured: &[&Measurement]| -> f64 {
                measured
                    .iter()
                    .map(|measurement| measurement.median_in_milliseconds)
                    .sum()
            };
            let budget = match metric.value {
                MetricValue::Memory { of_test, tolerance } => Budget {
                    value: tests.iter().map(|test| of_test(test)).sum(),
                    tolerance,
                },
                MetricValue::MeasuredOnce {
                    phase,
                    clock,
                    tolerance,
                } => Budget {
                    value: median_total(&measured(phase, clock)?),
                    tolerance,
                },
                MetricValue::Median(phase, clock) => {
                    let measurements = measured(phase, clock)?;
                    let value = median_total(&measurements);
                    Budget {
                        value,
                        tolerance: spread_tolerance(
                            value,
                            measurements
                                .iter()
                                .map(|measurement| measurement.mad_in_milliseconds),
                        ),
                    }
                }
            };
            Some((metric.name.to_owned(), budget))
        })
        .collect()
}

impl Bench {
    /// Verifies the totals of `groups` against their budgets in `section`,
    /// measuring a group over budget again before failing it.
    pub(super) fn verify_budgets(
        &mut self,
        kind: BudgetKind,
        section: &str,
        groups: &BTreeMap<String, BTreeSet<String>>,
        tests: &BTreeMap<String, TestMeasurements>,
    ) -> Result<()> {
        benchmark::verify_budgets(
            Path::new(BUDGETS_FILE),
            kind,
            section,
            &group_budgets(kind, groups, tests),
            |over| {
                let second = self.measure_again(|identity| over.contains(&identity.group_path))?;
                Ok((
                    group_budgets(kind, &second.complete_groups(over), &second.tests),
                    second.failed_groups.clone(),
                ))
            },
        )
    }
}
