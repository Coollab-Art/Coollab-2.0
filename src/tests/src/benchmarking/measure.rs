//! Measuring the tests: every phase of every variant, its frames sampled
//! until their median is known.

use super::Bench;
use crate::Result;
use crate::all_tests_to_run::all_tests;
use crate::describe_error;
use crate::run_tests::{advance, build_test_blackboard, compile_source};
use crate::test_definition::{TestDef, TestOutput, Variant};
use benchmark::{
    Measurement, MemoryMeasurements, TestMeasurements, in_milliseconds, median, median_interval,
};
use colored::Colorize;
use machine_info::resident_bytes;
use runtime::operations::prelude::Module;
use runtime::{OpProfiler, PullKind, Simulation};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use utils::{ImageSize, internal_error};
use variables::prelude::Blackboard;

/// How precisely a repeated phase's median must be known before it stops:
/// the half width of its 95% interval, relative.
const MEDIAN_PRECISION: f64 = 0.02;

/// What one pass over the tests measured.
pub(super) struct MeasuredRun {
    pub(super) tests: BTreeMap<String, TestMeasurements>,
    /// Which test each label belongs to.
    pub(super) identities: BTreeMap<String, TestIdentity>,
    /// The groups one of whose tests failed: their totals would come short.
    pub(super) failed_groups: BTreeSet<String>,
}

impl MeasuredRun {
    pub(super) fn tests_of(&self, group: &str) -> Vec<&TestMeasurements> {
        self.tests
            .iter()
            .filter(|(label, _)| {
                self.identities
                    .get(*label)
                    .is_some_and(|identity| identity.group_path == group)
            })
            .map(|(_, measurements)| measurements)
            .collect()
    }
}

/// Which test a label belongs to, to find it again for a second measure.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct TestIdentity {
    /// `TestDef::group_path`, as a budget names a group.
    pub(super) group_path: String,
    pub(super) name: String,
}

impl TestIdentity {
    pub(super) fn of(test: &TestDef) -> Self {
        Self {
            group_path: test.group_path(),
            name: test.name.clone(),
        }
    }
}

/// What one variant's frames read and write, the same for every frame.
struct VariantFrames {
    blackboard: Blackboard,
    render_size: Option<ImageSize>,
    profiler: Option<OpProfiler>,
}

/// One timed frame.
struct FrameSample {
    took: Duration,
    /// The GPU's own time, where the frame was profiled on a device with
    /// timestamps.
    gpu: Option<Duration>,
    /// Allocations from step to the GPU done - not the statistics around
    /// them, which allocate plenty.
    allocations: u64,
    /// What the store held after it, from the descriptors of what it made.
    tracked_vram_bytes: u64,
}

impl Bench {
    /// Every test measured, by label.
    pub(super) fn measure_all(&mut self, tests: Vec<TestDef>) -> MeasuredRun {
        let mut run = MeasuredRun {
            tests: BTreeMap::new(),
            identities: BTreeMap::new(),
            failed_groups: BTreeSet::new(),
        };
        for test in tests {
            let identity = TestIdentity::of(&test);
            for (label, measurements) in self.measure_test(test) {
                match measurements {
                    Ok(measurements) => {
                        print_row(&label, &measurements);
                        run.identities.insert(label.clone(), identity.clone());
                        run.tests.insert(label, measurements);
                    }
                    Err(error) => {
                        println!("  {}: {label}: {}", "FAILED".red(), describe_error(&error));
                        run.failed_groups.insert(identity.group_path.clone());
                    }
                }
            }
        }
        run
    }

    /// The tests `keep` accepts, found again and measured again.
    pub(super) fn measure_again(
        &mut self,
        keep: impl Fn(&TestIdentity) -> bool,
    ) -> Result<MeasuredRun> {
        let again = all_tests()?
            .into_iter()
            .filter(|test| keep(&TestIdentity::of(test)))
            .collect();
        Ok(self.measure_all(again))
    }

    /// Every source and variant of `test`, by the label its row and its JSON
    /// entry go by.
    fn measure_test(&mut self, mut test: TestDef) -> Vec<(String, Result<TestMeasurements>)> {
        let sources = std::mem::take(&mut test.sources);
        let mut measured = Vec::new();
        for source in sources {
            let source_name = source.name.clone();
            let compiled = (|| {
                let started = Instant::now();
                let node = (source.build_node)()?;
                let label = test.label(source_name.as_deref());
                let (module, output) = compile_source(&self.machine.tasks, &test, node, &label)?;
                Ok::<_, utils::Error>((module, output, started.elapsed()))
            })();
            for (index, variant) in test.variants.iter().enumerate() {
                let label = test.display_name(source_name.as_deref(), index, None);
                let measurements = match &compiled {
                    Ok((module, output, compile)) => {
                        self.measure_variant(module, *output, variant, *compile)
                    }
                    Err(error) => Err(error.clone()),
                };
                measured.push((label, measurements));
            }
        }
        measured
    }

    fn measure_variant(
        &mut self,
        module: &Arc<Module>,
        output: TestOutput,
        variant: &Variant,
        compile: Duration,
    ) -> Result<TestMeasurements> {
        let mut frames = VariantFrames {
            blackboard: build_test_blackboard(module, variant)?,
            render_size: (output == TestOutput::Image).then(|| variant.render_size()),
            profiler: self.is_profiled.then(OpProfiler::new),
        };
        if !self.driver_warmed_up {
            self.machine.runtime.clear_caches();
            let mut simulation = self.machine.runtime.instantiate(module.clone())?;
            self.timed_frame(&mut simulation, &mut frames)?;
            self.driver_warmed_up = true;
        }

        self.machine.runtime.clear_caches();
        let heap_at_start = self.allocator.reset_peak();
        let started = Instant::now();
        let mut simulation = self.machine.runtime.instantiate(module.clone())?;
        let instantiate = started.elapsed();
        let cold = self.timed_frame(&mut simulation, &mut frames)?;
        let mut tracked_vram_peak_bytes = cold.tracked_vram_bytes;
        // Dropped before the warm frames: what it holds would stay lent, and
        // they would allocate afresh what they should find in the pool.
        drop(simulation);

        // Instantiation included: it warms the constant ops, which a frame
        // then finds done.
        let mut warm_simulation: Option<Simulation> = None;
        let warm = self.sample_until_precise(|bench| {
            warm_simulation = None;
            bench.machine.runtime.keep_only_device_objects_in_cache();
            let started = Instant::now();
            let mut simulation = bench.machine.runtime.instantiate(module.clone())?;
            let instantiated = started.elapsed();
            let frame = bench.timed_frame(&mut simulation, &mut frames)?;
            warm_simulation = Some(simulation);
            Ok(FrameSample {
                took: instantiated + frame.took,
                ..frame
            })
        })?;
        let Some(mut simulation) = warm_simulation else {
            return Err(internal_error!("no warm frame ran"));
        };

        let steady =
            self.sample_until_precise(|bench| bench.timed_frame(&mut simulation, &mut frames))?;
        for sample in warm.iter().chain(&steady) {
            tracked_vram_peak_bytes = tracked_vram_peak_bytes.max(sample.tracked_vram_bytes);
        }
        let gpu_report = self.machine.runtime.gpu_resource_report();
        let memory = MemoryMeasurements {
            heap_peak_bytes: self
                .allocator
                .counts()
                .peak_bytes
                .saturating_sub(heap_at_start) as u64,
            allocations_per_steady_frame: steady
                .iter()
                .map(|sample| sample.allocations)
                .sum::<u64>() as f64
                / steady.len().max(1) as f64,
            tracked_vram_peak_bytes,
            gpu_allocated_bytes: gpu_report.allocated_bytes,
            gpu_reserved_bytes: gpu_report.reserved_bytes,
            resident_bytes: resident_bytes(),
        };

        Ok(TestMeasurements {
            compile: Measurement::from_samples(&[compile], &[]),
            instantiate: Measurement::from_samples(&[instantiate], &[]),
            cold_first_frame: measurement(&[cold]),
            warm_first_frame: measurement(&warm),
            steady_frame: measurement(&steady),
            memory,
        })
    }

    /// One frame - a step, then a render or a value - timed until the GPU has
    /// run it.
    fn timed_frame(
        &mut self,
        simulation: &mut Simulation,
        frames: &mut VariantFrames,
    ) -> Result<FrameSample> {
        let runtime = &mut self.machine.runtime;
        let allocations_before = self.allocator.counts().allocations;
        let started = Instant::now();
        advance(
            runtime,
            simulation,
            &mut frames.blackboard,
            frames.render_size,
            frames.profiler.as_mut(),
        )?;
        runtime.wait_until_idle()?;
        let took = started.elapsed();
        let allocations = self.allocator.counts().allocations - allocations_before;
        let gpu = match &mut frames.profiler {
            Some(profiler) => {
                runtime.poll_profiles(profiler)?;
                [PullKind::Step, PullKind::Render]
                    .iter()
                    .map(|kind| {
                        profiler
                            .latest(*kind)
                            .and_then(|profile| profile.total_gpu_time)
                    })
                    .sum::<Option<Duration>>()
            }
            None => None,
        };
        Ok(FrameSample {
            took,
            gpu,
            allocations,
            tracked_vram_bytes: runtime.cache_bytes_in_use().vram,
        })
    }

    /// Samples `measure` until the median is known to `MEDIAN_PRECISION` -
    /// from 5 to 200 samples - or the phase's time limit runs out after 5.
    fn sample_until_precise(
        &mut self,
        mut measure: impl FnMut(&mut Self) -> Result<FrameSample>,
    ) -> Result<Vec<FrameSample>> {
        const MIN_SAMPLES: usize = 5;
        const MAX_SAMPLES: usize = 200;
        let started = Instant::now();
        let mut samples: Vec<FrameSample> = Vec::new();
        // The interval is a bootstrap, costly next to a fast frame: asked
        // again only once the samples grew by a tenth.
        let mut next_check = MIN_SAMPLES;
        while samples.len() < MAX_SAMPLES {
            samples.push(measure(self)?);
            if samples.len() < next_check {
                continue;
            }
            if self.memory_only || started.elapsed() >= self.phase_time_limit {
                break;
            }
            next_check = samples.len() + (samples.len() / 10).max(1);
            let milliseconds =
                in_milliseconds(&samples.iter().map(|sample| sample.took).collect::<Vec<_>>());
            let center = median(&milliseconds).unwrap_or(0.0);
            if median_interval(&milliseconds)
                .is_some_and(|interval| interval.relative_half_width(center) <= MEDIAN_PRECISION)
            {
                break;
            }
        }
        Ok(samples)
    }
}

fn measurement(samples: &[FrameSample]) -> Measurement {
    let took: Vec<Duration> = samples.iter().map(|sample| sample.took).collect();
    let gpu: Vec<Duration> = samples.iter().filter_map(|sample| sample.gpu).collect();
    Measurement::from_samples(&took, &gpu)
}

fn print_row(label: &str, measurements: &TestMeasurements) {
    let cell = |measurement: &Measurement| {
        format!(
            "{:>8.2} ±{:<6.2}",
            measurement.median_in_milliseconds, measurement.mad_in_milliseconds
        )
    };
    let memory = &measurements.memory;
    let mebibytes = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
    println!(
        "  compile {:>8.2}  cold {:>8.2}  warm {}  steady {}  ms  heap {:>6.1}  vram {:>6.1}  MiB  {:>6.1} allocs/frame  {label}",
        measurements.compile.median_in_milliseconds,
        measurements.cold_first_frame.median_in_milliseconds,
        cell(&measurements.warm_first_frame),
        cell(&measurements.steady_frame),
        mebibytes(memory.heap_peak_bytes),
        mebibytes(memory.tracked_vram_peak_bytes),
        memory.allocations_per_steady_frame,
    );
}
