//! What a benchmark run measured, as JSON: every sample kept, so a later run
//! can be compared against it with the Mann-Whitney test, which needs every
//! sample, and the machine it ran on, since timings from two machines are
//! never compared.

use crate::{Comparison, compare, median, median_absolute_deviation, quantile};
use machine_info::PowerState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;
use utils::{OptionExt, Result, ResultExt, in_milliseconds, user_error};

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
    /// The groups every test of which ran and measured, each with its tests'
    /// labels: those whose budgets the run can record, now or later
    /// (`--update-budgets --from`). Empty in a report from before it was kept.
    #[serde(default)]
    pub complete_groups: BTreeMap<String, BTreeSet<String>>,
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
    pub cold_first_frame: FrameMeasurement,
    /// A fresh simulation - its instantiation in the CPU side - and its first
    /// frame on a store holding only device objects: every op that computes
    /// runs again, none that compiles. How expensive the graph is.
    pub warm_first_frame: FrameMeasurement,
    /// A frame after that, as the app makes them: only what changed runs (an
    /// animated graph's time-dependent ops; a static one's next to nothing).
    pub steady_frame: FrameMeasurement,
    pub memory: MemoryMeasurements,
}

/// A frame's work, on each side: never the wait for the GPU to be done at
/// its end, which swings between runs by a factor of several with the GPU's
/// clocks (`245-Frame Time Without the GPU Wait.md`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameMeasurement {
    /// From the step to the frame submitted: deciding, recording, and what
    /// it awaits - its jobs, and the GPU for a readback inside the pull.
    pub cpu: Measurement,
    /// The GPU's own time, from its timestamps: `None` on a device without.
    pub gpu: Option<Measurement>,
}

impl FrameMeasurement {
    /// One sample per frame on the CPU, and on the GPU when it timed them.
    pub fn from_samples(cpu: &[Duration], gpu: &[Duration]) -> Self {
        Self {
            cpu: Measurement::from_samples(cpu),
            gpu: (!gpu.is_empty()).then(|| Measurement::from_samples(gpu)),
        }
    }

    pub fn on(&self, clock: Clock) -> Option<&Measurement> {
        match clock {
            Clock::Cpu => Some(&self.cpu),
            Clock::Gpu => self.gpu.as_ref(),
        }
    }
}

/// Which processor's time a measurement is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clock {
    Cpu,
    Gpu,
}

impl std::fmt::Display for Clock {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
        })
    }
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
    /// The time `phase` took on `clock`: `None` on the GPU for a phase run on
    /// the CPU alone, or a device without timestamps.
    pub fn phase(&self, phase: Phase, clock: Clock) -> Option<&Measurement> {
        match (phase, clock) {
            (Phase::Compile, Clock::Cpu) => Some(&self.compile),
            (Phase::Instantiate, Clock::Cpu) => Some(&self.instantiate),
            (Phase::Compile | Phase::Instantiate, Clock::Gpu) => None,
            (Phase::ColdFirstFrame, clock) => self.cold_first_frame.on(clock),
            (Phase::WarmFirstFrame, clock) => self.warm_first_frame.on(clock),
            (Phase::SteadyFrame, clock) => self.steady_frame.on(clock),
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

/// One series of samples, and what they say.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Measurement {
    pub samples_in_nanoseconds: Vec<u64>,
    pub median_in_milliseconds: f64,
    /// The median absolute deviation: how spread the samples are.
    pub mad_in_milliseconds: f64,
    pub p95_in_milliseconds: f64,
    pub min_in_milliseconds: f64,
}

impl Measurement {
    pub fn from_samples(samples: &[Duration]) -> Self {
        let milliseconds: Vec<f64> = samples.iter().copied().map(in_milliseconds).collect();
        Self {
            samples_in_nanoseconds: samples
                .iter()
                .map(|sample| sample.as_nanos() as u64)
                .collect(),
            median_in_milliseconds: median(&milliseconds).unwrap_or(0.0),
            mad_in_milliseconds: median_absolute_deviation(&milliseconds).unwrap_or(0.0),
            p95_in_milliseconds: quantile(&milliseconds, 0.95).unwrap_or(0.0),
            min_in_milliseconds: quantile(&milliseconds, 0.0).unwrap_or(0.0),
        }
    }

    fn samples_in_milliseconds(&self) -> Vec<f64> {
        self.samples_in_nanoseconds
            .iter()
            .map(|nanoseconds| *nanoseconds as f64 / 1e6)
            .collect()
    }
}

/// A phase of a test that changed significantly between two runs, on one
/// clock.
#[derive(Debug, Clone)]
pub struct Change {
    pub test: String,
    pub phase: Phase,
    pub clock: Clock,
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
        verify_comparable(
            (&before.machine, before.build_profile),
            (&self.machine, self.build_profile),
        )?;
        let mut changes = Vec::new();
        for (test, after_test) in &self.tests {
            let Some(before_test) = before.tests.get(test) else {
                continue;
            };
            for phase in Phase::REPEATED {
                for clock in [Clock::Cpu, Clock::Gpu] {
                    let (Some(before), Some(after)) = (
                        before_test.phase(phase, clock),
                        after_test.phase(phase, clock),
                    ) else {
                        continue;
                    };
                    if let Some(comparison) = significant_change(before, after) {
                        changes.push(Change {
                            test: test.clone(),
                            phase,
                            clock,
                            comparison,
                        });
                    }
                }
            }
        }
        Ok(changes)
    }
}

/// A run of scenarios, each a timed action sampled again and again: the
/// editor bench's (a frame while dragging, a startup).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScenarioReport {
    pub machine: MachineInfo,
    pub build_profile: BuildProfile,
    pub power: PowerState,
    pub scenarios: BTreeMap<String, ScenarioMeasurements>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScenarioMeasurements {
    /// Each sample of its action, on the UI thread: what it never waits
    /// for, the GPU's work, is left out.
    pub cpu: Measurement,
    /// The most heap held at once while it ran, above what was held when it
    /// began.
    pub heap_peak_bytes: u64,
    /// The allocations one sample made, on average.
    pub allocations_per_sample: f64,
}

/// A scenario that changed significantly between two runs.
#[derive(Debug, Clone)]
pub struct ScenarioChange {
    pub scenario: String,
    pub comparison: Comparison,
}

impl ScenarioReport {
    /// The scenarios both runs measured that differ, by the thresholds
    /// above; an error between two machines or build profiles, as
    /// [`BenchmarkReport::changes_since`].
    pub fn changes_since(&self, before: &ScenarioReport) -> Result<Vec<ScenarioChange>> {
        verify_comparable(
            (&before.machine, before.build_profile),
            (&self.machine, self.build_profile),
        )?;
        Ok(self
            .scenarios
            .iter()
            .filter_map(|(scenario, after)| {
                let before = before.scenarios.get(scenario)?;
                Some(ScenarioChange {
                    scenario: scenario.clone(),
                    comparison: significant_change(&before.cpu, &after.cpu)?,
                })
            })
            .collect())
    }
}

/// Timings from two machines, or two build profiles, say nothing about the
/// code.
fn verify_comparable(
    (before_machine, before_profile): (&MachineInfo, BuildProfile),
    (after_machine, after_profile): (&MachineInfo, BuildProfile),
) -> Result<()> {
    if after_machine.identity() != before_machine.identity() {
        return Err(user_error!(
            "the runs come from two machines ({} and {}): their timings don't compare",
            before_machine.identity(),
            after_machine.identity()
        )
        .fix("compare runs measured on this machine"));
    }
    if after_profile != before_profile {
        return Err(user_error!(
            "the runs come from a {before_profile} and a {after_profile} build: their timings don't compare"
        )
        .fix("compare runs built with the same profile"));
    }
    Ok(())
}

/// How `after` differs from `before`, when it does by the thresholds above.
fn significant_change(before: &Measurement, after: &Measurement) -> Option<Comparison> {
    let comparison = compare(
        &before.samples_in_milliseconds(),
        &after.samples_in_milliseconds(),
    )?;
    let change_in_milliseconds =
        (after.median_in_milliseconds - before.median_in_milliseconds).abs();
    (comparison.p_value < SIGNIFICANCE_P_VALUE
        && comparison.relative_change.abs() >= SMALLEST_RELATIVE_CHANGE
        && change_in_milliseconds >= SMALLEST_CHANGE_IN_MILLISECONDS)
        .then_some(comparison)
}

impl MachineInfo {
    /// The machine as far as timings go: its CPU, its GPU and the backend it
    /// runs. A driver or an OS update keeps the machine, and moves its timings
    /// as a change of ours would.
    pub fn identity(&self) -> String {
        format!("{} | {} ({})", self.cpu, self.gpu, self.gpu_backend)
    }

    /// This machine, with the GPU `adapter` describes.
    pub fn of_this_machine(adapter: &wgpu::AdapterInfo) -> Result<Self> {
        Ok(Self {
            gpu: adapter.name.clone(),
            gpu_backend: adapter.backend.to_string(),
            gpu_driver: format!("{} {}", adapter.driver, adapter.driver_info),
            cpu: machine_info::cpu_brand()?,
            os: machine_info::os_name_and_version()?,
            ram_bytes: machine_info::total_ram_bytes()?,
        })
    }
}

/// A report a run wrote with `--out`.
pub fn read_report<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = utils::read_file(path)?
        .with_context(|| format!("there is no benchmark report at {}", path.display()))?;
    serde_json::from_slice(&bytes)
        .with_context(|| format!("{} is no benchmark report of this kind", path.display()))
        .fix("a report an older bench wrote may have another shape: run the bench again with `--out`")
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
        let measurement = FrameMeasurement::from_samples(&samples, &[]);
        let one = Measurement::from_samples(&[Duration::from_millis(1)]);
        BenchmarkReport {
            power: PowerState::default(),
            machine: machine(gpu),
            build_profile: BuildProfile::Optimized,
            tests: BTreeMap::from([(
                "test".to_owned(),
                TestMeasurements {
                    compile: one.clone(),
                    instantiate: one.clone(),
                    cold_first_frame: FrameMeasurement {
                        cpu: one.clone(),
                        gpu: None,
                    },
                    warm_first_frame: measurement.clone(),
                    steady_frame: measurement,
                    memory: MemoryMeasurements::default(),
                },
            )]),
            complete_groups: BTreeMap::new(),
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

    /// `report`, its steady frames timed on the GPU too.
    fn with_gpu(mut report: BenchmarkReport, gpu_milliseconds: f64) -> BenchmarkReport {
        let samples: Vec<Duration> = (0..30_u32)
            .map(|index| {
                Duration::from_secs_f64((gpu_milliseconds + f64::from(index % 5) * 0.01) / 1000.0)
            })
            .collect();
        for test in report.tests.values_mut() {
            test.steady_frame.gpu = Some(Measurement::from_samples(&samples));
        }
        report
    }

    /// The GPU side compared on its own: a slower GPU is a change of the GPU
    /// alone, and a run timing no GPU compares its CPU only.
    #[test]
    fn a_slower_gpu_is_a_change_on_the_gpu_clock() {
        let cpu = |index| 10.0 + f64::from(index % 5) * 0.1;
        let before = with_gpu(report("gpu", cpu), 1.0);
        let changes = with_gpu(report("gpu", cpu), 2.0)
            .changes_since(&before)
            .unwrap();
        assert!(!changes.is_empty());
        assert!(
            changes
                .iter()
                .all(|change| change.clock == Clock::Gpu && change.phase == Phase::SteadyFrame),
            "{changes:?}"
        );
        assert!(
            report("gpu", cpu)
                .changes_since(&before)
                .unwrap()
                .is_empty()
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
