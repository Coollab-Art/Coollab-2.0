//! The suite's budgets (`budgets.toml`), group by group: the totals of its
//! tests' memory, verified by `--memory-only` in a debug build as CI runs it,
//! and of their timings, verified by an optimized `cargo bench
//! --verify-budgets` on the machine that recorded them (`src/tests/README.md`,
//! `234-Tests Benchmark.md`).

use benchmark::{Budget, BuildProfile, MachineInfo, Phase, TestMeasurements, spread_tolerance};
use std::collections::BTreeMap;

pub(super) const BUDGETS_FILE: &str = "budgets.toml";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Metrics {
    Memory,
    Timings,
}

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

impl Metrics {
    /// Where its numbers mean something. Memory depends on the OS, on the GPU
    /// backend (wgpu's own allocations differ) and on the build profile (debug
    /// allocates where optimized code doesn't); timings on the machine.
    pub(super) fn section(self, machine: &MachineInfo, build_profile: BuildProfile) -> String {
        match self {
            Self::Memory => format!(
                "memory {} {} {build_profile}",
                std::env::consts::OS,
                machine.gpu_backend
            ),
            Self::Timings => format!("timings {} | {build_profile}", machine.identity()),
        }
    }

    fn metrics(self) -> [Metric; 3] {
        match self {
            Self::Memory => [
                Metric {
                    name: "heap_peak_bytes",
                    value: MetricValue::Memory {
                        of_test: |test| test.memory.heap_peak_bytes as f64,
                        // Background threads allocate a little, whenever.
                        tolerance: 0.10,
                    },
                },
                Metric {
                    name: "allocations_per_steady_frame",
                    value: MetricValue::Memory {
                        of_test: |test| test.memory.allocations_per_steady_frame,
                        tolerance: 0.10,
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
            Self::Timings => [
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

    /// A group's totals, metric by metric.
    pub(super) fn totals(self, tests: &[&TestMeasurements]) -> BTreeMap<String, f64> {
        self.budgets(tests)
            .into_iter()
            .map(|(metric, budget)| (metric, budget.value))
            .collect()
    }

    /// A group's totals as budgets, each with the tolerance its noise asks
    /// for.
    pub(super) fn budgets(self, tests: &[&TestMeasurements]) -> BTreeMap<String, Budget> {
        self.metrics()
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
}
