//! The suite's budgets (`budgets.toml`), group by group: the totals of its
//! tests' memory, verified by `--memory-only` in a debug build as CI runs it,
//! and of their timings, verified by an optimized `cargo bench
//! --verify-budgets` on the machine that recorded them (`src/tests/README.md`,
//! `234-Tests Benchmark.md`).

use benchmark::{Budget, BuildProfile, MachineInfo, TestMeasurements};
use std::collections::BTreeMap;

pub(super) const BUDGETS_FILE: &str = "budgets.toml";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Metrics {
    Memory,
    Timings,
}

/// One budgeted metric: its name in `budgets.toml`, a test's value of it, and
/// how far above its budget a total may land.
struct Metric {
    name: &'static str,
    of_test: fn(&TestMeasurements) -> f64,
    tolerance: Tolerance,
}

enum Tolerance {
    Relative(f64),
    /// Three times the spread of the samples (this median absolute
    /// deviation, per test), relative to the total, never under 5%.
    ThreeSpreads(fn(&TestMeasurements) -> f64),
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
            Self::Timings => format!(
                "timings {} | {} ({}) | {build_profile}",
                machine.cpu, machine.gpu, machine.gpu_backend
            ),
        }
    }

    fn metrics(self) -> [Metric; 3] {
        match self {
            Self::Memory => [
                Metric {
                    name: "heap_peak_bytes",
                    of_test: |test| test.memory.heap_peak_bytes as f64,
                    // Background threads allocate a little, whenever.
                    tolerance: Tolerance::Relative(0.10),
                },
                Metric {
                    name: "allocations_per_steady_frame",
                    of_test: |test| test.memory.allocations_per_steady_frame,
                    tolerance: Tolerance::Relative(0.10),
                },
                Metric {
                    name: "tracked_vram_peak_bytes",
                    of_test: |test| test.memory.tracked_vram_peak_bytes as f64,
                    // From the descriptors of what the store made: exact.
                    tolerance: Tolerance::Relative(0.0),
                },
            ],
            Self::Timings => [
                Metric {
                    name: "cold_first_frame_in_milliseconds",
                    of_test: |test| test.cold_first_frame.median_in_milliseconds,
                    // One sample per test: no spread to go by.
                    tolerance: Tolerance::Relative(0.15),
                },
                Metric {
                    name: "warm_first_frame_in_milliseconds",
                    of_test: |test| test.warm_first_frame.median_in_milliseconds,
                    tolerance: Tolerance::ThreeSpreads(|test| {
                        test.warm_first_frame.mad_in_milliseconds
                    }),
                },
                Metric {
                    name: "steady_frame_in_milliseconds",
                    of_test: |test| test.steady_frame.median_in_milliseconds,
                    tolerance: Tolerance::ThreeSpreads(|test| test.steady_frame.mad_in_milliseconds),
                },
            ],
        }
    }

    /// A group's totals, metric by metric.
    pub(super) fn totals(self, tests: &[&TestMeasurements]) -> BTreeMap<String, f64> {
        self.metrics()
            .iter()
            .map(|metric| (metric.name.to_owned(), total(metric, tests)))
            .collect()
    }

    /// A group's totals as budgets, each with the tolerance its noise asks
    /// for.
    pub(super) fn budgets(self, tests: &[&TestMeasurements]) -> BTreeMap<String, Budget> {
        self.metrics()
            .iter()
            .map(|metric| {
                let value = total(metric, tests);
                let tolerance = match metric.tolerance {
                    Tolerance::Relative(tolerance) => tolerance,
                    Tolerance::ThreeSpreads(mad) => {
                        let spread = tests.iter().map(|test| mad(test).powi(2)).sum::<f64>().sqrt();
                        let tolerance = if value > 0.0 { 3.0 * spread / value } else { 0.0 };
                        tolerance.max(0.05)
                    }
                };
                (metric.name.to_owned(), Budget { value, tolerance })
            })
            .collect()
    }
}

fn total(metric: &Metric, tests: &[&TestMeasurements]) -> f64 {
    tests.iter().map(|test| (metric.of_test)(test)).sum()
}
