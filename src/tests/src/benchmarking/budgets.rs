//! The suite's budgets (`budgets.toml`), group by group: the totals of its
//! tests' memory, checked by `--memory-only` in a debug build as CI runs it,
//! and of their timings, checked by an optimized `cargo bench` on the machine
//! that recorded them (`src/tests/README.md`, `234-Tests Benchmark.md`).

use super::build_profile;
use benchmark::{Budget, MachineInfo, TestMeasurements};
use std::collections::BTreeMap;

pub(super) const BUDGETS_FILE: &str = "budgets.toml";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Metrics {
    Memory,
    Timings,
}

impl Metrics {
    /// Where its numbers mean something. Memory depends on the OS, on the GPU
    /// backend (wgpu's own allocations differ) and on the build profile (debug
    /// allocates where optimized code doesn't); timings on the machine.
    pub(super) fn section(self, machine: &MachineInfo) -> String {
        match self {
            Self::Memory => format!(
                "memory {} {} {}",
                std::env::consts::OS,
                machine.gpu_backend.to_lowercase(),
                build_profile()
            ),
            Self::Timings => format!(
                "timings {} | {} ({}) | {}",
                machine.cpu,
                machine.gpu,
                machine.gpu_backend,
                build_profile()
            ),
        }
    }

    /// A group's totals, metric by metric.
    pub(super) fn totals(self, tests: &[&TestMeasurements]) -> BTreeMap<String, f64> {
        self.budgets(tests)
            .into_iter()
            .map(|(metric, budget)| (metric, budget.value))
            .collect()
    }

    /// What to record for a group's totals: each with the tolerance its noise
    /// asks for.
    pub(super) fn budgets(self, tests: &[&TestMeasurements]) -> BTreeMap<String, Budget> {
        let sum = |metric: fn(&TestMeasurements) -> f64| tests.iter().map(|test| metric(test)).sum();
        let budget = |value: f64, tolerance: f64| Budget { value, tolerance };
        match self {
            Self::Memory => BTreeMap::from([
                (
                    "heap_peak_bytes".to_owned(),
                    // Background threads allocate a little, whenever.
                    budget(sum(|test| test.memory.heap_peak_bytes as f64), 0.10),
                ),
                (
                    "allocations_per_steady_frame".to_owned(),
                    budget(sum(|test| test.memory.allocations_per_steady_frame), 0.10),
                ),
                (
                    "tracked_vram_peak_bytes".to_owned(),
                    // From the descriptors of what the store made: exact.
                    budget(sum(|test| test.memory.tracked_vram_peak_bytes as f64), 0.0),
                ),
            ]),
            Self::Timings => {
                // Three times the spread of the samples, never under 5%; a
                // cold frame has one sample per test and no spread to go by.
                let spread_tolerance = |median: fn(&TestMeasurements) -> f64,
                                        mad: fn(&TestMeasurements) -> f64| {
                    let total: f64 = sum(median);
                    let spread = tests.iter().map(|test| mad(test).powi(2)).sum::<f64>().sqrt();
                    let tolerance = if total > 0.0 { 3.0 * spread / total } else { 0.0 };
                    budget(total, tolerance.max(0.05))
                };
                BTreeMap::from([
                    (
                        "cold_first_frame_ms".to_owned(),
                        budget(sum(|test| test.cold_first_frame.median_in_milliseconds), 0.15),
                    ),
                    (
                        "warm_first_frame_ms".to_owned(),
                        spread_tolerance(
                            |test| test.warm_first_frame.median_in_milliseconds,
                            |test| test.warm_first_frame.mad_in_milliseconds,
                        ),
                    ),
                    (
                        "steady_frame_ms".to_owned(),
                        spread_tolerance(
                            |test| test.steady_frame.median_in_milliseconds,
                            |test| test.steady_frame.mad_in_milliseconds,
                        ),
                    ),
                ])
            }
        }
    }
}
