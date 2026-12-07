//! Measuring the tests: every phase of every variant, its frames sampled
//! until their median is known.

use super::Bench;
use crate::Result;
use crate::all_tests_to_run::all_tests;
use crate::run_tests::{compile_source, compile_with_signature, instantiate, step_and_render};
use crate::test_definition::{Authored, Judgement, NamedVariant, Source, TestDef, Variant};
use crate::test_inputs::RootSignature;
use crate::test_inputs::TestArguments;
use crate::{describe_error, is_beyond_the_gpu};
use benchmark::{
    FrameMeasurement, Measurement, MemoryMeasurements, TestMeasurements, sample_until_precise,
};
use colored::Colorize;
use runtime::operations::prelude::Executable;
use runtime::{OpProfiler, PullKind, Simulation};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use utils::in_mebibytes;
use utils::internal_error;

/// What one pass over the tests measured.
pub(super) struct MeasuredRun {
    pub(super) tests: BTreeMap<String, TestMeasurements>,
    /// Which test each label belongs to.
    pub(super) identities: BTreeMap<String, TestIdentity>,
    /// The groups one of whose tests failed: their totals would come short.
    pub(super) failed_groups: BTreeSet<String>,
}

impl MeasuredRun {
    /// Each of `groups` none of whose tests failed, with its tests' labels.
    /// A group's total is only comparable when all of its tests ran: the
    /// caller passes only the groups whose every test it ran.
    pub(super) fn complete_groups<'a>(
        &self,
        groups: impl IntoIterator<Item = &'a String>,
    ) -> BTreeMap<String, BTreeSet<String>> {
        let mut complete: BTreeMap<String, BTreeSet<String>> = groups
            .into_iter()
            .filter(|group| !self.failed_groups.contains(*group))
            .map(|group| (group.clone(), BTreeSet::new()))
            .collect();
        for (label, identity) in &self.identities {
            if let Some(labels) = complete.get_mut(&identity.group_path) {
                labels.insert(label.clone());
            }
        }
        complete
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
    inputs: TestArguments,
    profiler: Option<OpProfiler>,
    /// The next frame to run, on its clock (`TestClock::of_frame`).
    frame: u32,
}

/// One timed frame.
struct FrameSample {
    /// From the step to the frame submitted (`FrameMeasurement::cpu`).
    cpu: Duration,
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
                    // A group missing a test, failed or one this GPU cannot run, has no total.
                    Err(error) => {
                        if is_beyond_the_gpu(&error) {
                            println!("  {}: {label}: {error}", "SKIPPED".yellow());
                        } else {
                            println!("  {}: {label}: {}", "FAILED".red(), describe_error(&error));
                        }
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
    /// entry go by. A checked test's frames are timed as a compared test's
    /// are, from frame 0 on, its check aside: what its graph costs a frame.
    fn measure_test(&mut self, mut test: TestDef) -> Vec<(String, Result<TestMeasurements>)> {
        let sources = std::mem::take(&mut test.sources);
        match &test.judgement {
            Ok(Judgement::Compared(variants)) => {
                self.measure_sources(&test, sources, variants, |tasks, node, label| {
                    let compiled = compile_source(tasks, &test, variants, node, label)?;
                    Ok((compiled.executable, compiled.signature))
                })
            }
            Ok(Judgement::Checked { variants, .. }) => {
                self.measure_sources(&test, sources, variants, compile_with_signature)
            }
            Err(error) => vec![(test.label(None), Err(error.clone()))],
        }
    }

    /// Every variant of every one of `sources`, compiled by `compile`.
    fn measure_sources(
        &mut self,
        test: &TestDef,
        sources: Vec<Source>,
        variants: &[impl NamedVariant],
        compile: impl Fn(
            &tasks::Tasks,
            Box<dyn compiler::hir_graph::ErasedHirNode>,
            &str,
        ) -> Result<(Arc<Executable>, RootSignature)>,
    ) -> Vec<(String, Result<TestMeasurements>)> {
        let mut measured = Vec::new();
        for source in sources {
            let source_name = source.name.clone();
            let compiled = (|| {
                let started = Instant::now();
                let root = (source.build_root)()?;
                let label = test.label(source_name.as_deref());
                let (executable, signature) = compile(&self.machine.tasks, root.node, &label)?;
                Ok::<_, utils::Error>((executable, signature, root.authored, started.elapsed()))
            })();
            for (index, variant) in variants.iter().enumerate() {
                let label = test.display_name(variants, source_name.as_deref(), index, None);
                let measurements = match &compiled {
                    Ok((executable, signature, authored, compile)) => self.measure_variant(
                        executable,
                        signature,
                        authored,
                        variant.variant(),
                        *compile,
                    ),
                    Err(error) => Err(error.clone()),
                };
                measured.push((label, measurements));
            }
        }
        measured
    }

    fn measure_variant(
        &mut self,
        executable: &Arc<Executable>,
        signature: &RootSignature,
        authored: &Authored,
        variant: &Variant,
        compile: Duration,
    ) -> Result<TestMeasurements> {
        let render_size = (signature.reads_render_size())
            .then(|| variant.render_size())
            .transpose()?;
        let mut frames = VariantFrames {
            inputs: TestArguments::resolve(
                &variant.inputs,
                signature,
                render_size,
                variant.clock.clone(),
            )?,
            profiler: self.is_profiled.then(OpProfiler::new),
            frame: 0,
        };
        if !self.driver_warmed_up {
            self.machine.runtime.clear_caches();
            let mut simulation = instantiate(&self.machine.runtime, executable, authored)?;
            self.timed_frame(&mut simulation, &mut frames)?;
            self.driver_warmed_up = true;
        }

        self.machine.runtime.clear_caches();
        let heap_at_start = self.allocator.reset_peak();
        let started = Instant::now();
        let mut simulation = instantiate(&self.machine.runtime, executable, authored)?;
        let instantiated = started.elapsed();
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
            let mut simulation = instantiate(&bench.machine.runtime, executable, authored)?;
            let instantiated = started.elapsed();
            let frame = bench.timed_frame(&mut simulation, &mut frames)?;
            warm_simulation = Some(simulation);
            Ok(FrameSample {
                cpu: instantiated + frame.cpu,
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
        let allocator = self.machine.runtime.gpu_allocator_totals();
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
            gpu_allocated_bytes: allocator.map(|totals| totals.allocated_bytes),
            gpu_reserved_bytes: allocator.map(|totals| totals.reserved_bytes),
            resident_bytes: machine_info::process_resident_bytes().ok(),
        };

        Ok(TestMeasurements {
            compile: Measurement::from_samples(&[compile]),
            instantiate: Measurement::from_samples(&[instantiated]),
            cold_first_frame: measurement(&[cold]),
            warm_first_frame: measurement(&warm),
            steady_frame: measurement(&steady),
            memory,
        })
    }

    /// One frame - a step, then a render or a value - timed on the CPU until
    /// submitted, then on the GPU by its timestamps; the wait for the GPU in
    /// between, untimed (`FrameMeasurement`).
    fn timed_frame(
        &mut self,
        simulation: &mut Simulation,
        frames: &mut VariantFrames,
    ) -> Result<FrameSample> {
        let runtime = &mut self.machine.runtime;
        let allocations_before = self.allocator.counts().allocations;
        let started = Instant::now();
        step_and_render(
            runtime,
            simulation,
            &frames.inputs,
            frames.frame,
            frames.profiler.as_mut(),
        )?;
        frames.frame += 1;
        let cpu = started.elapsed();
        runtime.wait_until_idle()?;
        let allocations = self.allocator.counts().allocations - allocations_before;
        let gpu = match &mut frames.profiler {
            Some(profiler) => {
                runtime.poll_profiles(profiler)?;
                [PullKind::Step, PullKind::Render]
                    .iter()
                    .map(|kind| {
                        profiler
                            .latest(*kind)
                            .and_then(|profile| profile.gpu_time.timed())
                    })
                    .sum::<Option<Duration>>()
            }
            None => None,
        };
        Ok(FrameSample {
            cpu,
            gpu,
            allocations,
            tracked_vram_bytes: runtime.cache_bytes_in_use().vram,
        })
    }

    /// Samples `measure` until the median is known
    /// (`benchmark::sample_until_precise`).
    fn sample_until_precise(
        &mut self,
        mut measure: impl FnMut(&mut Self) -> Result<FrameSample>,
    ) -> Result<Vec<FrameSample>> {
        let (time_limit, memory_only) = (self.phase_time_limit, self.memory_only);
        sample_until_precise(
            time_limit,
            memory_only,
            |sample: &FrameSample| sample.cpu,
            || measure(self),
        )
    }
}

fn measurement(samples: &[FrameSample]) -> FrameMeasurement {
    let cpu: Vec<Duration> = samples.iter().map(|sample| sample.cpu).collect();
    let gpu: Vec<Duration> = samples.iter().filter_map(|sample| sample.gpu).collect();
    FrameMeasurement::from_samples(&cpu, &gpu)
}

fn print_row(label: &str, measurements: &TestMeasurements) {
    // The CPU's median and spread, then the GPU's median where it was timed.
    let cell = |frame: &FrameMeasurement| {
        let gpu = frame.gpu.as_ref().map_or_else(
            || "     -".to_owned(),
            |gpu| format!("{:>6.2}", gpu.median_in_milliseconds),
        );
        format!(
            "{:>8.2} ±{:<5.2} gpu {gpu}",
            frame.cpu.median_in_milliseconds, frame.cpu.mad_in_milliseconds
        )
    };
    let memory = &measurements.memory;
    println!(
        "  compile {:>8.2}  cold {}  warm {}  steady {}  ms  heap {:>6.1}  vram {:>6.1}  MiB  {:>6.1} allocs/frame  {label}",
        measurements.compile.median_in_milliseconds,
        cell(&measurements.cold_first_frame),
        cell(&measurements.warm_first_frame),
        cell(&measurements.steady_frame),
        in_mebibytes(memory.heap_peak_bytes),
        in_mebibytes(memory.tracked_vram_peak_bytes),
        memory.allocations_per_steady_frame,
    );
}
