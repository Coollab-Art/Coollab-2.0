//! What a benchmark run measured, as JSON: every sample kept, so a later run
//! can be compared against it with the Mann-Whitney test, which needs every
//! sample, and the machine it ran on, since timings from two machines are
//! never compared.

use crate::{Comparison, PowerState, compare, median, median_absolute_deviation, quantile};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;
use utils::{OptionExt, Result, ResultExt, user_error};

/// A whole run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkReport {
    pub machine: MachineInfo,
    pub build_profile: BuildProfile,
    /// Whether the machine may have been throttling.
    #[serde(default)]
    pub power: PowerState,
    /// By test.
    pub tests: BTreeMap<String, TestMeasurements>,
}

/// The cargo profile a run was built with: timings of a debug build mean
/// nothing next to an optimized one's, and it allocates differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildProfile {
    Debug,
    Optimized,
}

impl BuildProfile {
    /// The profile this code was built with.
    pub fn of_this_build() -> Self {
        if cfg!(debug_assertions) {
            Self::Debug
        } else {
            Self::Optimized
        }
    }
}

impl std::fmt::Display for BuildProfile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Debug => "debug",
            Self::Optimized => "optimized",
        })
    }
}

/// What a run's timings depend on, besides the code: `identity` says which
/// of it makes two runs comparable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineInfo {
    pub gpu: String,
    pub gpu_backend: String,
    pub gpu_driver: String,
    pub cpu: String,
    pub os: String,
    pub ram_bytes: u64,
}

/// One test's phases, and its memory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestMeasurements {
    /// Building and compiling its graph, once.
    pub compile: Measurement,
    /// Its simulation made, its constant ops warmed, on an empty store.
    pub instantiate: Measurement,
    /// Its first frame on an empty store, instantiation left out: what
    /// opening it costs, shaders and pipelines made included.
    pub cold_first_frame: Measurement,
    /// A fresh simulation, instantiation included, and its first frame on a
    /// store holding only device objects: every op that computes runs again,
    /// none that compiles. How expensive the graph is.
    pub warm_first_frame: Measurement,
    /// A frame after that, as the app makes them: only what changed runs (an
    /// animated graph's time-dependent ops; a static one's next to nothing).
    pub steady_frame: Measurement,
    pub memory: MemoryMeasurements,
}

/// A timed phase of a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Compile,
    Instantiate,
    ColdFirstFrame,
    WarmFirstFrame,
    SteadyFrame,
}

impl Phase {
    /// The phases sampled until their median is known: the others have one
    /// sample per run, which no test can tell apart from another.
    pub const REPEATED: [Phase; 2] = [Phase::WarmFirstFrame, Phase::SteadyFrame];
}

impl std::fmt::Display for Phase {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Compile => "compile",
            Self::Instantiate => "instantiate",
            Self::ColdFirstFrame => "cold first frame",
            Self::WarmFirstFrame => "warm first frame",
            Self::SteadyFrame => "steady frame",
        })
    }
}

impl TestMeasurements {
    pub fn phase(&self, phase: Phase) -> &Measurement {
        match phase {
            Phase::Compile => &self.compile,
            Phase::Instantiate => &self.instantiate,
            Phase::ColdFirstFrame => &self.cold_first_frame,
            Phase::WarmFirstFrame => &self.warm_first_frame,
            Phase::SteadyFrame => &self.steady_frame,
        }
    }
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
    /// their task manager, the allocator and the driver included. `None`
    /// where the OS would not tell.
    pub resident_bytes: Option<u64>,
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
        let milliseconds = in_milliseconds(samples);
        Self {
            samples_in_nanoseconds: samples
                .iter()
                .map(|sample| sample.as_nanos() as u64)
                .collect(),
            median_in_milliseconds: median(&milliseconds).unwrap_or(0.0),
            mad_in_milliseconds: median_absolute_deviation(&milliseconds).unwrap_or(0.0),
            p95_in_milliseconds: quantile(&milliseconds, 0.95).unwrap_or(0.0),
            min_in_milliseconds: quantile(&milliseconds, 0.0).unwrap_or(0.0),
            gpu_median_in_milliseconds: median(&in_milliseconds(gpu_samples)),
        }
    }

    fn samples_in_milliseconds(&self) -> Vec<f64> {
        self.samples_in_nanoseconds
            .iter()
            .map(|nanoseconds| *nanoseconds as f64 / 1e6)
            .collect()
    }
}

/// Durations as the milliseconds the statistics take.
pub fn in_milliseconds(durations: &[Duration]) -> Vec<f64> {
    durations
        .iter()
        .map(|duration| duration.as_secs_f64() * 1000.0)
        .collect()
}

/// A phase of a test that changed significantly between two runs.
#[derive(Debug, Clone)]
pub struct Change {
    pub test: String,
    pub phase: Phase,
    pub comparison: Comparison,
}

/// Below this p-value a difference is significant. Comparing hundreds of
/// phases at it still flags a few by chance, so a flagged one is measured
/// again before anyone acts on it.
pub const SIGNIFICANCE_P_VALUE: f64 = 0.01;
/// A significant change smaller than this, relative, is not reported.
pub const SMALLEST_RELATIVE_CHANGE: f64 = 0.03;
/// A change smaller than this, in milliseconds, is the clock's jitter on a
/// phase that takes next to nothing, however significant.
pub const SMALLEST_CHANGE_IN_MILLISECONDS: f64 = 0.05;

impl BenchmarkReport {
    /// The repeated phases of the tests both runs measured that differ, by
    /// the thresholds above. An error when the machines or the build profiles
    /// differ: their timings say nothing about the code.
    pub fn changes_since(&self, before: &BenchmarkReport) -> Result<Vec<Change>> {
        if self.machine.identity() != before.machine.identity() {
            return Err(user_error!(
                "the runs come from two machines ({} and {}): their timings don't compare",
                before.machine.identity(),
                self.machine.identity()
            )
            .fix("compare runs measured on this machine"));
        }
        if self.build_profile != before.build_profile {
            return Err(user_error!(
                "the runs come from a {} and a {} build: their timings don't compare",
                before.build_profile,
                self.build_profile
            )
            .fix("compare runs built with the same profile"));
        }
        let mut changes = Vec::new();
        for (test, after_test) in &self.tests {
            let Some(before_test) = before.tests.get(test) else {
                continue;
            };
            for phase in Phase::REPEATED {
                let (before_phase, after_phase) =
                    (before_test.phase(phase), after_test.phase(phase));
                let Some(comparison) = compare(
                    &before_phase.samples_in_milliseconds(),
                    &after_phase.samples_in_milliseconds(),
                ) else {
                    continue;
                };
                let change_in_milliseconds = (after_phase.median_in_milliseconds
                    - before_phase.median_in_milliseconds)
                    .abs();
                if comparison.p_value < SIGNIFICANCE_P_VALUE
                    && comparison.relative_change.abs() >= SMALLEST_RELATIVE_CHANGE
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

/// This process's resident memory, in bytes, where the OS tells it.
pub fn resident_bytes() -> Option<u64> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let mut system = System::new().ok()?;
    let pid = Pid::from_u32(std::process::id());
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    system.process(pid).map(|process| process.memory())
}

impl MachineInfo {
    /// The machine as far as timings go: its CPU, its GPU and the backend it
    /// runs. A driver or an OS update keeps the machine, and moves its timings
    /// as a change of ours would.
    pub fn identity(&self) -> String {
        format!("{} | {} ({})", self.cpu, self.gpu, self.gpu_backend)
    }

    /// This machine, its GPU described by the caller (wgpu's adapter info).
    pub fn of_this_machine(gpu: String, gpu_backend: String, gpu_driver: String) -> Result<Self> {
        use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
        let os = format!(
            "{} {}",
            System::name().context("reading the OS's name")?,
            System::os_version().context("reading the OS's version")?
        );
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing())
                .with_memory(MemoryRefreshKind::nothing().with_ram()),
        )
        .context("reading the CPU and the RAM")?;
        Ok(Self {
            gpu,
            gpu_backend,
            gpu_driver,
            cpu: system
                .cpus()
                .first()
                .context("reading the CPU's name")?
                .brand()
                .trim()
                .to_owned(),
            os,
            ram_bytes: system.total_memory(),
        })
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
            build_profile: BuildProfile::Optimized,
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
                .any(|change| change.phase == Phase::WarmFirstFrame),
            "{changes:?}"
        );
    }

    #[test]
    fn two_machines_or_two_build_profiles_do_not_compare() {
        let before = report("one gpu", |_| 10.0);
        assert!(
            report("another gpu", |_| 10.0)
                .changes_since(&before)
                .is_err()
        );
        let debug = BenchmarkReport {
            build_profile: BuildProfile::Debug,
            ..report("one gpu", |_| 10.0)
        };
        assert!(debug.changes_since(&before).is_err());
    }
}
