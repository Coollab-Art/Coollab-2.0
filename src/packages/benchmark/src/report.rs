//! What a benchmark run measured, as JSON: every sample kept, so a later run
//! can be compared against it with the test that needs them, and the machine
//! it ran on, since timings from two machines are never compared.

use crate::{Comparison, PowerState, compare, median, median_absolute_deviation, quantile};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

/// A whole run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkReport {
    pub machine: MachineInfo,
    /// The cargo profile the run was built with: timings of a debug build mean
    /// nothing next to a release one's.
    pub build_profile: String,
    /// Whether the machine may have been throttling.
    #[serde(default)]
    pub power: PowerState,
    /// By test.
    pub tests: BTreeMap<String, TestMeasurements>,
}

/// What a run's timings depend on, besides the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineInfo {
    pub gpu: String,
    pub gpu_backend: String,
    pub gpu_driver: String,
    pub cpu: String,
    pub os: String,
    pub ram_bytes: u64,
}

/// One test's phases.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestMeasurements {
    /// Building and compiling its graph, once.
    pub compile: Measurement,
    /// Its simulation made, its constant ops warmed, on an empty store.
    pub instantiate: Measurement,
    /// Its first frame on an empty store: what opening it costs, shaders and
    /// pipelines made included.
    pub cold_first_frame: Measurement,
    /// A fresh simulation and its first frame on a store holding only device
    /// objects: every op that computes runs again, none that compiles. How
    /// expensive the graph is.
    pub warm_first_frame: Measurement,
    /// A frame after that, as the app makes them: only what changed runs (an
    /// animated graph's time-dependent ops; a static one's next to nothing).
    pub steady_frame: Measurement,
    pub memory: MemoryMeasurements,
}

/// What a test held, measured while it ran.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemoryMeasurements {
    /// The most heap held at once above what was held when the test began:
    /// what the test itself needed, whatever earlier tests left.
    pub heap_peak_bytes: u64,
    /// Allocations a steady frame made, on average: close to none, and a jump
    /// says something allocates per op per frame.
    pub allocations_per_steady_frame: f64,
    /// The most bytes of the textures and buffers we made, from their
    /// descriptors: the same on every machine.
    pub tracked_vram_peak_bytes: u64,
    /// What the driver says it allocated, and reserved, where it
    /// sub-allocates.
    pub gpu_allocated_bytes: Option<u64>,
    pub gpu_reserved_bytes: Option<u64>,
    /// The process's resident memory when the test ended: what a user sees in
    /// their task manager, the allocator and the driver included.
    pub resident_bytes: u64,
}

/// One phase's samples, and what they say.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Measurement {
    pub samples_in_nanoseconds: Vec<u64>,
    pub median_in_milliseconds: f64,
    /// The median absolute deviation: how spread the samples are.
    pub mad_in_milliseconds: f64,
    pub p95_in_milliseconds: f64,
    pub min_in_milliseconds: f64,
    /// The median of the GPU's time for each sample, where the device has
    /// timestamps.
    pub gpu_median_in_milliseconds: Option<f64>,
}

impl Measurement {
    pub fn from_samples(samples: &[Duration], gpu_samples: &[Duration]) -> Self {
        let milliseconds: Vec<f64> = samples
            .iter()
            .map(|sample| sample.as_secs_f64() * 1000.0)
            .collect();
        let gpu: Vec<f64> = gpu_samples
            .iter()
            .map(|sample| sample.as_secs_f64() * 1000.0)
            .collect();
        Self {
            samples_in_nanoseconds: samples
                .iter()
                .map(|sample| sample.as_nanos() as u64)
                .collect(),
            median_in_milliseconds: median(&milliseconds).unwrap_or(0.0),
            mad_in_milliseconds: median_absolute_deviation(&milliseconds).unwrap_or(0.0),
            p95_in_milliseconds: quantile(&milliseconds, 0.95).unwrap_or(0.0),
            min_in_milliseconds: quantile(&milliseconds, 0.0).unwrap_or(0.0),
            gpu_median_in_milliseconds: median(&gpu),
        }
    }

    fn samples_in_milliseconds(&self) -> Vec<f64> {
        self.samples_in_nanoseconds
            .iter()
            .map(|nanoseconds| *nanoseconds as f64 / 1e6)
            .collect()
    }
}

/// A phase of a test that changed significantly between two runs.
#[derive(Debug, Clone)]
pub struct Change {
    pub test: String,
    pub phase: &'static str,
    pub comparison: Comparison,
}

/// Below this p-value, and above this relative change, a difference is
/// reported: comparing hundreds of phases at p < 0.01 still flags a few by
/// chance, so a flagged one is measured again before anyone acts on it.
const SIGNIFICANCE: f64 = 0.01;
const SMALLEST_CHANGE: f64 = 0.03;
/// A change smaller than this, in milliseconds, is the clock's jitter on a
/// phase that takes next to nothing, however significant.
const SMALLEST_CHANGE_IN_MILLISECONDS: f64 = 0.05;

impl BenchmarkReport {
    /// The phases of the tests both runs measured that differ: significant
    /// and at least 3% apart. An error when the machines differ: their
    /// timings say nothing about the code.
    pub fn changes_since(&self, before: &BenchmarkReport) -> Result<Vec<Change>, String> {
        if self.machine != before.machine {
            return Err(format!(
                "the runs come from two machines ({:?} and {:?}): their timings don't compare",
                before.machine, self.machine
            ));
        }
        let mut changes = Vec::new();
        for (test, after) in &self.tests {
            let Some(before) = before.tests.get(test) else {
                continue;
            };
            for (phase, after, before) in [
                ("compile", &after.compile, &before.compile),
                ("instantiate", &after.instantiate, &before.instantiate),
                (
                    "cold first frame",
                    &after.cold_first_frame,
                    &before.cold_first_frame,
                ),
                (
                    "warm first frame",
                    &after.warm_first_frame,
                    &before.warm_first_frame,
                ),
                ("steady frame", &after.steady_frame, &before.steady_frame),
            ] {
                let Some(comparison) = compare(
                    &before.samples_in_milliseconds(),
                    &after.samples_in_milliseconds(),
                ) else {
                    continue;
                };
                let change_in_milliseconds =
                    (after.median_in_milliseconds - before.median_in_milliseconds).abs();
                if comparison.p_value < SIGNIFICANCE
                    && comparison.relative_change.abs() >= SMALLEST_CHANGE
                    && change_in_milliseconds >= SMALLEST_CHANGE_IN_MILLISECONDS
                {
                    changes.push(Change {
                        test: test.clone(),
                        phase,
                        comparison,
                    });
                }
            }
        }
        Ok(changes)
    }
}

/// This process's resident memory, in bytes: 0 where it can't be read.
pub fn resident_bytes() -> u64 {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let Ok(mut system) = System::new() else {
        return 0;
    };
    let pid = Pid::from_u32(std::process::id());
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    system.process(pid).map_or(0, |process| process.memory())
}

impl MachineInfo {
    /// This machine, its GPU described by the caller (wgpu's adapter info).
    pub fn of_this_machine(gpu: String, gpu_backend: String, gpu_driver: String) -> Self {
        use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
        let unknown = |error: sysinfo::Error| format!("unknown ({error})");
        let os = format!(
            "{} {}",
            System::name().unwrap_or_else(unknown),
            System::os_version().unwrap_or_else(unknown)
        );
        let (cpu, ram_bytes) = match System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing())
                .with_memory(MemoryRefreshKind::nothing().with_ram()),
        ) {
            Ok(system) => (
                system
                    .cpus()
                    .first()
                    .map_or_else(|| "unknown".to_owned(), |cpu| cpu.brand().trim().to_owned()),
                system.total_memory(),
            ),
            Err(error) => (unknown(error), 0),
        };
        Self {
            gpu,
            gpu_backend,
            gpu_driver,
            cpu,
            os,
            ram_bytes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(gpu: &str) -> MachineInfo {
        MachineInfo {
            gpu: gpu.to_owned(),
            gpu_backend: "Vulkan".to_owned(),
            gpu_driver: "1".to_owned(),
            cpu: "cpu".to_owned(),
            os: "os".to_owned(),
            ram_bytes: 1,
        }
    }

    fn report(gpu: &str, warm_milliseconds: impl Fn(u32) -> f64) -> BenchmarkReport {
        let samples: Vec<Duration> = (0..30)
            .map(|index| Duration::from_secs_f64(warm_milliseconds(index) / 1000.0))
            .collect();
        let measurement = Measurement::from_samples(&samples, &[]);
        let one = Measurement::from_samples(&[Duration::from_millis(1)], &[]);
        BenchmarkReport {
            power: PowerState::default(),
            machine: machine(gpu),
            build_profile: "optimized".to_owned(),
            tests: BTreeMap::from([(
                "test".to_owned(),
                TestMeasurements {
                    compile: one.clone(),
                    instantiate: one.clone(),
                    cold_first_frame: one.clone(),
                    warm_first_frame: measurement.clone(),
                    steady_frame: measurement,
                    memory: MemoryMeasurements::default(),
                },
            )]),
        }
    }

    #[test]
    fn a_slower_warm_frame_is_a_change_and_the_same_one_is_not() {
        let before = report("gpu", |index| 10.0 + f64::from(index % 5) * 0.1);
        let same = report("gpu", |index| 10.0 + f64::from((index + 2) % 5) * 0.1);
        let slower = report("gpu", |index| 12.0 + f64::from(index % 5) * 0.1);
        assert!(same.changes_since(&before).unwrap().is_empty());
        let changes = slower.changes_since(&before).unwrap();
        assert!(
            changes
                .iter()
                .any(|change| change.phase == "warm first frame"),
            "{changes:?}"
        );
    }

    #[test]
    fn two_machines_do_not_compare() {
        let before = report("one gpu", |_| 10.0);
        let after = report("another gpu", |_| 10.0);
        assert!(after.changes_since(&before).is_err());
    }
}
