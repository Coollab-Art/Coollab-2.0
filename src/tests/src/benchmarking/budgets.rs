//! The suite's budgets (`budgets.toml`), group by group: the totals of its
//! tests' memory, verified by `--memory-only` in a debug build as CI runs it,
//! and of their timings, verified by an optimized `cargo bench
//! --verify-budgets` on the machine that recorded them (`src/tests/README.md`,
//! `234-Tests Benchmark.md`).

use super::Bench;
use super::measure::MeasuredRun;
use crate::Result;
use benchmark::{
    Budget, BudgetKind, GroupBudgets, MEMORY_TOLERANCE, Phase, TestMeasurements, spread_tolerance,
};
use std::collections::BTreeMap;
use std::path::Path;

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
    /// A phase's median, allowed as far above as its samples spread
    /// (`spread_tolerance`).
    Median(Phase),
    /// A phase measured once per test: no spread to go by, so a fixed
    /// tolerance, relative.
    MeasuredOnce { phase: Phase, tolerance: f64 },
}

fn metrics(kind: BudgetKind) -> [Metric; 3] {
    match kind {
        BudgetKind::Memory => [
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
        BudgetKind::Timings => [
            Metric {
                name: "cold_first_frame_in_milliseconds",
                value: MetricValue::MeasuredOnce {
                    phase: Phase::ColdFirstFrame,
                    tolerance: 0.15,
                },
            },
            Metric {
                name: "warm_first_frame_in_milliseconds",
                value: MetricValue::Median(Phase::WarmFirstFrame),
            },
            Metric {
                name: "steady_frame_in_milliseconds",
                value: MetricValue::Median(Phase::SteadyFrame),
            },
        ],
    }
}

/// Each of `groups`' totals as budgets, each with the tolerance its noise
/// asks for.
pub(super) fn group_budgets(
    kind: BudgetKind,
    groups: &[&String],
    run: &MeasuredRun,
) -> GroupBudgets {
    groups
        .iter()
        .map(|group| ((*group).clone(), budgets_of(kind, &run.tests_of(group))))
        .collect()
}

fn budgets_of(kind: BudgetKind, tests: &[&TestMeasurements]) -> BTreeMap<String, Budget> {
    metrics(kind)
        .into_iter()
        .map(|metric| {
            let median_total = |phase: Phase| -> f64 {
                tests
                    .iter()
                    .map(|test| test.phase(phase).median_in_milliseconds)
                    .sum()
            };
            let budget = match metric.value {
                MetricValue::Memory { of_test, tolerance } => Budget {
                    value: tests.iter().map(|test| of_test(test)).sum(),
                    tolerance,
                },
                MetricValue::MeasuredOnce { phase, tolerance } => Budget {
                    value: median_total(phase),
                    tolerance,
                },
                MetricValue::Median(phase) => {
                    let value = median_total(phase);
                    Budget {
                        value,
                        tolerance: spread_tolerance(
                            value,
                            tests
                                .iter()
                                .map(|test| test.phase(phase).mad_in_milliseconds),
                        ),
                    }
                }
            };
            (metric.name.to_owned(), budget)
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
        groups: &[&String],
        run: &MeasuredRun,
    ) -> Result<()> {
        benchmark::verify_budgets(
            Path::new(BUDGETS_FILE),
            section,
            &group_budgets(kind, groups, run),
            |over| {
                let second = self.measure_again(|identity| over.contains(&identity.group_path))?;
                let measured: Vec<&String> = over.iter().collect();
                Ok((
                    group_budgets(kind, &measured, &second),
                    second.failed_groups.clone(),
                ))
            },
        )
    }
}
