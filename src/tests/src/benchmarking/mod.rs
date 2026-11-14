//! `cargo bench -p tests`: every test timed, phase by phase - its compile, its
//! instantiation, its cold first frame, its warm first frame (a store holding
//! only device objects: everything that computes runs, nothing compiles), and
//! its steady frames - each repeated until its median is known to 2%, with
//! every sample written to `--out` and compared against `--compare`
//! (`guidelines/profiling.md`).

use crate::Result;
use crate::all_tests_to_run::{all_tests, tests_to_run};
use crate::describe_error;
use crate::parse_cli_args::FilterArgs;
use crate::run_tests::{FRAME_DELTA, build_test_blackboard, test_output};
use crate::test_definition::{TestDef, TestOutput, Variant};
use benchmark::{BenchmarkReport, MachineInfo, Measurement, TestMeasurements, median_interval};
use clap::Parser;
use colored::Colorize;
use compiler::expand;
use compiler::ir::codegen;
use glsl_utils::NAGA_STACK_SIZE;
use runtime::operations::prelude::Module;
use runtime::{Await, OpProfiler, PullKind, Runtime, Simulation};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tasks::Tasks;
use utils::{ImageSize, ResultExt};
use variables::prelude::Blackboard;

/// Every test timed. Filter like the snapshot suite.
#[derive(Parser)]
struct BenchCli {
    #[command(flatten)]
    filters: FilterArgs,

    /// Write every sample to FILE, as JSON, for a later `--compare`
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,

    /// Compare against a run saved with `--out`: prints the phases that
    /// changed, significantly and by at least 3%. Only from the same machine.
    #[arg(long, value_name = "FILE")]
    compare: Option<PathBuf>,

    /// How long one phase of one test may keep measuring, in seconds, when
    /// its median is not known to 2% yet
    #[arg(long, value_name = "SECONDS", default_value_t = 2.0)]
    phase_budget: f64,

    /// Passed by `cargo bench`; nothing to do with it.
    #[arg(long, hide = true)]
    bench: bool,
}

/// `cargo bench -p tests`.
pub fn run_benchmark() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", format!("ERROR: {}", describe_error(&error)).red());
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let cli = BenchCli::parse();
    let absolute = |path: Option<PathBuf>| path.map(std::path::absolute).transpose();
    let out = absolute(cli.out).context("the current directory is unreadable")?;
    let compare_with = absolute(cli.compare).context("the current directory is unreadable")?;
    // As the snapshot suite does: test data names paths from the crate root.
    std::env::set_current_dir(env!("CARGO_MANIFEST_DIR"))
        .context("Failed to set the working directory to the crate root")?;
    let tests = tests_to_run(all_tests()?, &cli.filters.into_filters())?;
    let mut bench = Bench {
        runtime: Runtime::new_headless()?,
        tasks: Tasks::new(tasks::Config {
            worker_stack_size: Some(NAGA_STACK_SIZE),
            ..tasks::Config::default()
        })?,
        phase_budget: Duration::from_secs_f64(cli.phase_budget),
    };
    let info = bench.runtime.gpu().adapter.get_info();
    let machine = MachineInfo::of_this_machine(
        info.name.clone(),
        format!("{:?}", info.backend),
        format!("{} {}", info.driver, info.driver_info),
    );
    println!(
        "GPU: {} ({:?}), CPU: {}",
        machine.gpu, info.backend, machine.cpu
    );
    if cfg!(debug_assertions) {
        println!(
            "{}",
            "This is a debug build: its timings mean little. `cargo bench` builds optimized."
                .yellow()
        );
    }

    let mut measured = BTreeMap::new();
    let mut dry_run_done = false;
    for test in tests {
        for (label, measurements) in bench.measure_test(test, &mut dry_run_done) {
            match measurements {
                Ok(measurements) => {
                    print_row(&label, &measurements);
                    measured.insert(label, measurements);
                }
                Err(error) => println!("  {}: {label}: {}", "FAILED".red(), describe_error(&error)),
            }
        }
    }
    bench.tasks.shutdown();

    let report = BenchmarkReport {
        machine,
        build_profile: if cfg!(debug_assertions) {
            "debug"
        } else {
            "optimized"
        }
        .to_owned(),
        tests: measured,
    };
    if let Some(path) = &out {
        let json = serde_json::to_string_pretty(&report)
            .internal_context("a benchmark report serializes")?;
        utils::create_parent_folder(path)?;
        utils::write_atomically(path, json.as_bytes())?;
        println!("Samples written to {}", path.display());
    }
    if let Some(path) = &compare_with {
        print_changes(&report, path)?;
    }
    Ok(())
}

/// What the benchmark runs on.
struct Bench {
    runtime: Runtime,
    tasks: Tasks,
    phase_budget: Duration,
}

impl Bench {
    /// Every source and variant of `test`, by the label its row and its JSON
    /// entry go by.
    fn measure_test(
        &mut self,
        mut test: TestDef,
        dry_run_done: &mut bool,
    ) -> Vec<(String, Result<TestMeasurements>)> {
        let sources = std::mem::take(&mut test.sources);
        let mut measured = Vec::new();
        for source in sources {
            let source_name = source.name.clone();
            let compiled = (|| {
                let started = Instant::now();
                let node = (source.build_node)()?;
                let output = test_output(node.as_ref())?;
                let label = test.label(source_name.as_deref());
                let module = self
                    .tasks
                    .run_and_wait(format!("Compile {label}"), |task| async move {
                        Ok(codegen(&expand(node)?, &task).await?.0)
                    })?;
                Ok::<_, utils::Error>((Arc::new(module), output, started.elapsed()))
            })();
            for (index, variant) in test.variants.iter().enumerate() {
                let label = test.display_name(source_name.as_deref(), index, None);
                let measurements = match &compiled {
                    Ok((module, output, compile)) => {
                        if !*dry_run_done {
                            // The driver's first compiles in a process are slower
                            // than any after: one discarded run, so "cold" means
                            // cold for us, not for the driver.
                            let _ = self.measure_variant(module, *output, variant, *compile);
                            *dry_run_done = true;
                        }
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
        let render_size = (output == TestOutput::Image).then(|| variant.render_size());
        let mut blackboard = build_test_blackboard(module, variant)?;
        let mut profiler = OpProfiler::new();

        self.runtime.clear_caches();
        let started = Instant::now();
        let mut simulation = self.runtime.instantiate(module.clone())?;
        let instantiate = started.elapsed();
        let (cold, cold_gpu) =
            self.timed_frame(&mut simulation, &mut blackboard, render_size, &mut profiler)?;

        let mut warm_simulation = None;
        let (warm, warm_gpu) = self.repeat(|bench| {
            bench.runtime.keep_only_device_objects_in_cache();
            let started = Instant::now();
            let mut simulation = bench.runtime.instantiate(module.clone())?;
            let instantiated = started.elapsed();
            let (frame, gpu) =
                bench.timed_frame(&mut simulation, &mut blackboard, render_size, &mut profiler)?;
            warm_simulation = Some(simulation);
            Ok((instantiated + frame, gpu))
        })?;

        let mut simulation = warm_simulation.unwrap_or(simulation);
        let (steady, steady_gpu) = self.repeat(|bench| {
            bench.timed_frame(&mut simulation, &mut blackboard, render_size, &mut profiler)
        })?;

        Ok(TestMeasurements {
            compile: Measurement::from_samples(&[compile], &[]),
            instantiate: Measurement::from_samples(&[instantiate], &[]),
            cold_first_frame: Measurement::from_samples(
                &[cold],
                &cold_gpu.into_iter().collect::<Vec<_>>(),
            ),
            warm_first_frame: Measurement::from_samples(&warm, &warm_gpu),
            steady_frame: Measurement::from_samples(&steady, &steady_gpu),
        })
    }

    /// One frame - a step, then a render or a value - timed until the GPU has
    /// run it, and its GPU time when the device has timestamps.
    fn timed_frame(
        &mut self,
        simulation: &mut Simulation,
        blackboard: &mut Blackboard,
        render_size: Option<ImageSize>,
        profiler: &mut OpProfiler,
    ) -> Result<(Duration, Option<Duration>)> {
        let started = Instant::now();
        self.runtime
            .step_by::<Await>(
                simulation,
                blackboard,
                FRAME_DELTA,
                render_size,
                Some(profiler),
            )?
            .into_done()?;
        match render_size {
            Some(render_size) => {
                self.runtime
                    .render::<Await>(simulation, blackboard, render_size, Some(profiler))?
                    .into_done()?;
            }
            None => {
                self.runtime
                    .execute_value::<Await>(simulation, blackboard, Some(profiler))?
                    .into_done()?;
            }
        }
        self.runtime.wait_until_idle()?;
        let took = started.elapsed();
        self.runtime.poll_profiles(profiler)?;
        let gpu = [PullKind::Step, PullKind::Render]
            .iter()
            .map(|kind| {
                profiler
                    .latest(*kind)
                    .and_then(|profile| profile.total_gpu_time)
            })
            .sum::<Option<Duration>>();
        Ok((took, gpu))
    }

    /// Samples `measure` until the median is known to 2% - from 5 to 200
    /// samples - or the phase's budget runs out after 5.
    fn repeat(
        &mut self,
        mut measure: impl FnMut(&mut Self) -> Result<(Duration, Option<Duration>)>,
    ) -> Result<(Vec<Duration>, Vec<Duration>)> {
        const MIN_SAMPLES: usize = 5;
        const MAX_SAMPLES: usize = 200;
        let started = Instant::now();
        let (mut samples, mut gpu_samples) = (Vec::new(), Vec::new());
        while samples.len() < MAX_SAMPLES {
            let (took, gpu) = measure(self)?;
            samples.push(took);
            gpu_samples.extend(gpu);
            if samples.len() < MIN_SAMPLES {
                continue;
            }
            let milliseconds: Vec<f64> = samples
                .iter()
                .map(|sample| sample.as_secs_f64() * 1000.0)
                .collect();
            let center = benchmark::median(&milliseconds).unwrap_or(0.0);
            let is_precise = median_interval(&milliseconds)
                .is_some_and(|interval| interval.relative_half_width(center) <= 0.02);
            if is_precise || started.elapsed() >= self.phase_budget {
                break;
            }
        }
        Ok((samples, gpu_samples))
    }
}

fn print_row(label: &str, measurements: &TestMeasurements) {
    let cell = |measurement: &Measurement| {
        format!(
            "{:>8.2} ±{:<6.2}",
            measurement.median_in_milliseconds, measurement.mad_in_milliseconds
        )
    };
    println!(
        "  compile {:>8.2}  cold {:>8.2}  warm {}  steady {}  ms  {label}",
        measurements.compile.median_in_milliseconds,
        measurements.cold_first_frame.median_in_milliseconds,
        cell(&measurements.warm_first_frame),
        cell(&measurements.steady_frame),
    );
}

fn print_changes(report: &BenchmarkReport, baseline: &std::path::Path) -> Result<()> {
    let json = std::fs::read_to_string(baseline)
        .with_context(|| format!("reading the baseline {}", baseline.display()))?;
    let before: BenchmarkReport = serde_json::from_str(&json)
        .with_context(|| format!("the baseline {} is no benchmark report", baseline.display()))?;
    let changes = report
        .changes_since(&before)
        .map_err(|reason| utils::user_error!("{reason}"))?;
    if changes.is_empty() {
        println!("No significant change since {}.", baseline.display());
        return Ok(());
    }
    println!(
        "Changes since {} (p < 0.01, at least 3%):",
        baseline.display()
    );
    for change in changes {
        let percent = change.comparison.relative_change * 100.0;
        let line = format!("  {percent:+6.1}%  {}  {}", change.phase, change.test);
        println!(
            "{}",
            if percent > 0.0 {
                line.red()
            } else {
                line.green()
            }
        );
    }
    Ok(())
}
