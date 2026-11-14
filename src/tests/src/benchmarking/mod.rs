//! `cargo bench -p tests`: every test timed, phase by phase - its compile, its
//! instantiation and its cold first frame once, its warm first frame (a store
//! holding only device objects: everything that computes runs, nothing
//! compiles) and its steady frames until their median is known to 2% - with
//! every sample written to `--out` and compared against `--compare`
//! (`guidelines/profiling.md`). Each group's totals can be checked against
//! `budgets.toml` (`budgets`). Why these phases: `234-Tests Benchmark.md`.

mod budgets;

use crate::Result;
use crate::all_tests_to_run::{Filters, all_tests, tests_to_run};
use crate::describe_error;
use crate::run_tests::{advance, build_test_blackboard, compile_source};
use crate::test_definition::{TestDef, TestOutput, Variant};
use crate::test_kind::Kind;
use benchmark::{
    BenchmarkReport, BuildProfile, Budgets, Change, MachineInfo, Measurement, MemoryMeasurements,
    MetricVerdict, PowerState, SIGNIFICANCE_P_VALUE, SMALLEST_CHANGE_IN_MILLISECONDS,
    SMALLEST_RELATIVE_CHANGE, TestMeasurements, Verdict, in_milliseconds, median,
    median_interval, resident_bytes,
};
use budgets::{BUDGETS_FILE, Metrics};
use clap::Parser;
use colored::Colorize;
use glsl_utils::NAGA_STACK_SIZE;
use runtime::operations::prelude::Module;
use runtime::{OpProfiler, PullKind, Runtime, Simulation};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tasks::Tasks;
use utils::{ImageSize, ResultExt, user_error};
use variables::prelude::Blackboard;

/// How precisely a repeated phase's median must be known before it stops:
/// the half width of its 95% interval, relative.
const MEDIAN_PRECISION: f64 = 0.02;

/// Every test timed. Filter like the snapshot suite.
#[derive(Parser)]
struct BenchCli {
    #[command(flatten)]
    filters: Filters,

    /// Write every sample to FILE, as JSON, for a later `--compare`
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,

    /// Compare against a run saved with `--out`: prints the warm and steady
    /// frames that changed significantly. Only from the same machine and
    /// build profile
    #[arg(long, value_name = "FILE")]
    compare: Option<PathBuf>,

    /// Run this binary and OTHER, test by test, alternating which goes
    /// first, and print what OTHER changed: the fairest A/B, since both see
    /// the same machine state
    #[arg(long, value_name = "OTHER", conflicts_with = "compare")]
    ab: Option<PathBuf>,

    /// How long one phase of one test may keep sampling, in seconds, when its
    /// median is not known to 2% yet
    #[arg(long = "phase-time-limit", value_name = "SECONDS", default_value_t = 2.0)]
    phase_time_limit_in_seconds: f64,

    /// Measure memory only - no timing repetitions, no dry run - and verify
    /// each group's memory against its budget: what CI runs, in debug
    #[arg(long)]
    memory_only: bool,

    /// Verify each group's timings against its budget for this machine
    #[arg(long, conflicts_with_all = ["ab", "memory_only"])]
    verify_budgets: bool,

    /// Record each group that fully ran as its budget in `budgets.toml`, for
    /// this platform (memory) or this machine (timings). Say why in the
    /// commit message when a budget goes up
    #[arg(long, conflicts_with_all = ["ab", "verify_budgets"])]
    update_budgets: bool,

    /// Passed by `cargo bench`; nothing to do with it.
    #[arg(long, hide = true)]
    bench: bool,
}

/// What a run does with the budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BudgetAction {
    None,
    Verify,
    Record,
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
    let other = absolute(cli.ab).context("the current directory is unreadable")?;
    // As the snapshot suite does: test data names paths from the crate root.
    std::env::set_current_dir(env!("CARGO_MANIFEST_DIR"))
        .context("Failed to set the working directory to the crate root")?;
    let phase_time_limit = Duration::from_secs_f64(cli.phase_time_limit_in_seconds);
    if let Some(other) = &other {
        return run_ab(other, &cli.filters, phase_time_limit);
    }
    let metrics = if cli.memory_only {
        Metrics::Memory
    } else {
        Metrics::Timings
    };
    let budget_action = if cli.update_budgets {
        BudgetAction::Record
    } else if cli.memory_only || cli.verify_budgets {
        BudgetAction::Verify
    } else {
        BudgetAction::None
    };
    let power = PowerState::of_this_machine();
    if metrics == Metrics::Timings {
        if let Some(reason) = power.throttling_reason() {
            if budget_action != BudgetAction::None {
                return Err(user_error!(
                    "timing budgets are neither verified nor recorded: {reason}"
                )
                .fix("plug the machine in and leave the power-saving mode, then run again"));
            }
            println!(
                "{}",
                format!("Timings will be slower and noisier than usual: {reason}.").yellow()
            );
        }
        if BuildProfile::of_this_build() == BuildProfile::Debug {
            println!(
                "{}",
                "This is a debug build: its timings mean little. `cargo bench` builds optimized."
                    .yellow()
            );
        }
    }

    let all = all_tests()?;
    let tests_by_group = count_by_group(&all);
    let tests = tests_to_run(all, &cli.filters)?;
    // A group's total is only comparable when all of its tests ran.
    let complete_groups: BTreeSet<String> = count_by_group(&tests)
        .into_iter()
        .filter(|(group, count)| tests_by_group.get(group) == Some(count))
        .map(|(group, _)| group)
        .collect();
    let mut bench = Bench {
        runtime: Runtime::new_headless()?,
        tasks: Tasks::new(tasks::Config {
            worker_stack_size: Some(NAGA_STACK_SIZE),
            ..tasks::Config::default()
        })?,
        phase_time_limit,
        memory_only: cli.memory_only,
        driver_warmed_up: cli.memory_only,
    };
    let info = bench.runtime.gpu().adapter.get_info();
    let machine = MachineInfo::of_this_machine(
        info.name.clone(),
        info.backend.to_string(),
        format!("{} {}", info.driver, info.driver_info),
    )?;
    println!(
        "GPU: {} ({}), CPU: {}",
        machine.gpu, machine.gpu_backend, machine.cpu
    );

    let run = bench.measure_all(tests);
    let report = BenchmarkReport {
        machine,
        build_profile: BuildProfile::of_this_build(),
        power,
        tests: run.tests.clone(),
    };
    if let Some(path) = &out {
        let json = serde_json::to_string_pretty(&report)
            .internal_context("a benchmark report serializes")?;
        utils::create_parent_folder(path)?;
        utils::write_atomically(path, json.as_bytes())?;
        println!("Samples written to {}", path.display());
    }
    if let Some(path) = &compare_with {
        let before = read_report(path)?;
        if let Some(reason) = before.power.throttling_reason() {
            println!(
                "{}",
                format!("The baseline may have been throttled: {reason}.").yellow()
            );
        }
        let changes = bench.persistent_changes(&report, &before, &run.identities)?;
        print_changes(&changes, &path.display().to_string());
    }
    let section = metrics.section(&report.machine, report.build_profile);
    let groups: Vec<&String> = complete_groups
        .iter()
        .filter(|group| !run.failed_groups.contains(*group))
        .collect();
    let result = match budget_action {
        BudgetAction::None => Ok(()),
        BudgetAction::Record => record_budgets(metrics, &section, &groups, &run),
        BudgetAction::Verify => bench.verify_budgets(metrics, &section, &groups, &run),
    };
    bench.tasks.shutdown();
    result
}

/// What one pass over the tests measured.
struct MeasuredRun {
    tests: BTreeMap<String, TestMeasurements>,
    /// Which test each label belongs to.
    identities: BTreeMap<String, TestIdentity>,
    /// The groups one of whose tests failed: their totals would come short.
    failed_groups: BTreeSet<String>,
}

impl MeasuredRun {
    fn tests_of(&self, group: &str) -> Vec<&TestMeasurements> {
        self.tests
            .iter()
            .filter(|(label, _)| {
                self.identities
                    .get(*label)
                    .is_some_and(|identity| identity.group_key() == group)
            })
            .map(|(_, measurements)| measurements)
            .collect()
    }
}

/// Which test a label belongs to, to find it again for a second measure.
#[derive(Clone, PartialEq, Eq)]
struct TestIdentity {
    kind: Kind,
    group: String,
    name: String,
}

impl TestIdentity {
    fn of(test: &TestDef) -> Self {
        Self {
            kind: test.kind,
            group: test.group.clone(),
            name: test.name.clone(),
        }
    }

    /// `<kind>/<group>`, as a budget names a group.
    fn group_key(&self) -> String {
        format!("{}/{}", self.kind, self.group)
    }
}

fn count_by_group(tests: &[TestDef]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for test in tests {
        *counts.entry(TestIdentity::of(test).group_key()).or_default() += 1;
    }
    counts
}

fn read_budgets() -> Result<Budgets> {
    match std::fs::read_to_string(BUDGETS_FILE) {
        Ok(text) => Budgets::from_toml(&text).with_context(|| format!("reading {BUDGETS_FILE}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Budgets::default()),
        Err(error) => Err(error).with_context(|| format!("reading {BUDGETS_FILE}")),
    }
}

/// Records the totals of `groups` as their budgets in `section`.
fn record_budgets(
    metrics: Metrics,
    section: &str,
    groups: &[&String],
    run: &MeasuredRun,
) -> Result<()> {
    let mut budgets = read_budgets()?;
    for group in groups {
        budgets.set_group(section, group, metrics.budgets(&run.tests_of(group)));
    }
    utils::write_atomically(Path::new(BUDGETS_FILE), budgets.to_toml().as_bytes())?;
    println!(
        "Budgets of {} groups recorded in {BUDGETS_FILE}, section '{section}'.",
        groups.len()
    );
    Ok(())
}

/// Prints each budget over, lowerable or missing, and fails when one is over.
/// `measured_once` are the groups whose second measure failed.
fn report_verdicts(
    verdicts: &[MetricVerdict],
    section: &str,
    proposed_budgets: &Budgets,
    measured_once: &BTreeSet<String>,
) -> Result<()> {
    let mut over = 0;
    for verdict in verdicts {
        let MetricVerdict {
            group,
            metric,
            measured,
            verdict,
        } = verdict;
        match verdict {
            Verdict::Over(budget) => {
                over += 1;
                let once = if measured_once.contains(group) {
                    " (measured once: its second measure failed)"
                } else {
                    ""
                };
                println!(
                    "  {}  {group}  {metric}: {measured:.2}, its budget {:.2} (+{:.0}% allowed){once}",
                    "OVER BUDGET".red(),
                    budget.value,
                    budget.tolerance * 100.0
                );
            }
            Verdict::Lowerable(budget) => println!(
                "  {group}  {metric}: {measured:.2}, {:.0}% under its budget {:.2}: `--update-budgets` can lower it",
                (1.0 - measured / budget.value) * 100.0,
                budget.value
            ),
            Verdict::Within | Verdict::Unbudgeted => {}
        }
    }
    let unbudgeted_groups: BTreeSet<&str> = verdicts
        .iter()
        .filter(|verdict| verdict.verdict == Verdict::Unbudgeted)
        .map(|verdict| verdict.group.as_str())
        .collect();
    if !unbudgeted_groups.is_empty() {
        // On CI, nobody can run `--update-budgets` on its machine: the table
        // to paste is right here.
        println!(
            "No budget yet for {} groups in section '{section}': `--update-budgets` records them, or add to {BUDGETS_FILE}:\n{}",
            unbudgeted_groups.len(),
            proposed_budgets.to_toml()
        );
    }
    if over > 0 {
        return Err(user_error!("{over} budgets exceeded").fix(
            "if the growth is deliberate, record it with `--update-budgets` and say why in the commit message; if CI's GPU driver changed, record the new numbers it printed",
        ));
    }
    Ok(())
}

fn read_report(path: &Path) -> Result<BenchmarkReport> {
    let json = std::fs::read_to_string(path)
        .with_context(|| format!("reading the benchmark report {}", path.display()))?;
    serde_json::from_str(&json)
        .with_context(|| format!("{} is no benchmark report", path.display()))
}

/// Measures each test that `filters` keeps in this binary and in `other`,
/// one process per test and side, alternating which side goes first, and
/// prints what `other` changed.
fn run_ab(other: &Path, filters: &Filters, phase_time_limit: Duration) -> Result<()> {
    let this = std::env::current_exe().context("finding this benchmark's own binary")?;
    let folder = tempfile::tempdir().context("making a folder for the A/B runs")?;
    let (mut this_report, mut other_report): (Option<BenchmarkReport>, Option<BenchmarkReport>) =
        (None, None);
    for (index, test) in tests_to_run(all_tests()?, filters)?.into_iter().enumerate() {
        let mut sides = [
            (&this, &mut this_report, "this"),
            (&other.to_path_buf(), &mut other_report, "other"),
        ];
        if index % 2 == 1 {
            sides.reverse();
        }
        for (exe, merged, side) in sides {
            let out = folder.path().join(format!("{side}.json"));
            let status = std::process::Command::new(exe)
                .args([
                    "--kind",
                    &test.kind.to_string(),
                    "--group",
                    &test.group,
                    "--test",
                    &test.name,
                ])
                .args([
                    "--phase-time-limit",
                    &phase_time_limit.as_secs_f64().to_string(),
                    "--out",
                ])
                .arg(&out)
                .status()
                .with_context(|| format!("running {}", exe.display()))?;
            if !status.success() {
                println!(
                    "  {}: {} failed on {}",
                    "FAILED".red(),
                    exe.display(),
                    test.name
                );
                continue;
            }
            let report = read_report(&out)?;
            match merged {
                Some(merged) => merged.tests.extend(report.tests),
                None => *merged = Some(report),
            }
        }
    }
    let (Some(this_report), Some(other_report)) = (this_report, other_report) else {
        return Err(user_error!("no test ran on both sides"));
    };
    let changes = other_report.changes_since(&this_report)?;
    print_changes(&changes, &format!("this binary, in {}", other.display()));
    Ok(())
}

/// What the benchmark runs on.
struct Bench {
    runtime: Runtime,
    tasks: Tasks,
    phase_time_limit: Duration,
    /// Every repeated phase takes its minimum of samples, and there is no
    /// dry run: only the memory numbers matter.
    memory_only: bool,
    /// The driver's first compiles in a process are slower than any after:
    /// the first test is measured once and discarded, so "cold" means cold
    /// for us, not for the driver.
    driver_warmed_up: bool,
}

/// What one variant's frames counted, besides their time.
#[derive(Default)]
struct FrameCounts {
    /// The most VRAM the store held after a frame.
    tracked_vram_peak_bytes: u64,
    /// Allocations the frames made, from step to the GPU done - not the
    /// statistics around them, which allocate plenty.
    allocations: u64,
}

impl Bench {
    /// Every test measured, by label.
    fn measure_all(&mut self, tests: Vec<TestDef>) -> MeasuredRun {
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
                        run.failed_groups.insert(identity.group_key());
                    }
                }
            }
        }
        run
    }

    /// Verifies the totals of `groups` against their budgets in `section`,
    /// measuring a group over budget again before failing it: only a
    /// regression that persists fails.
    fn verify_budgets(
        &mut self,
        metrics: Metrics,
        section: &str,
        groups: &[&String],
        run: &MeasuredRun,
    ) -> Result<()> {
        let budgets = read_budgets()?;
        let verdicts_of = |run: &MeasuredRun, group: &str| {
            budgets.verdicts(section, group, &metrics.totals(&run.tests_of(group)))
        };
        let mut verdicts: Vec<MetricVerdict> = groups
            .iter()
            .flat_map(|group| verdicts_of(run, group))
            .collect();
        let over_groups: BTreeSet<String> = verdicts
            .iter()
            .filter(|verdict| matches!(verdict.verdict, Verdict::Over(_)))
            .map(|verdict| verdict.group.clone())
            .collect();
        let mut measured_once = BTreeSet::new();
        if !over_groups.is_empty() {
            println!(
                "Measuring the {} groups over budget again...",
                over_groups.len()
            );
            let again = all_tests()?
                .into_iter()
                .filter(|test| over_groups.contains(&TestIdentity::of(test).group_key()))
                .collect();
            let second = self.measure_all(again);
            for group in &over_groups {
                if second.failed_groups.contains(group) {
                    measured_once.insert(group.clone());
                    continue;
                }
                verdicts.retain(|verdict| &verdict.group != group);
                verdicts.extend(verdicts_of(&second, group));
            }
        }
        let mut proposed_budgets = Budgets::default();
        for verdict in &verdicts {
            if verdict.verdict == Verdict::Unbudgeted {
                proposed_budgets.set_group(
                    section,
                    &verdict.group,
                    metrics.budgets(&run.tests_of(&verdict.group)),
                );
            }
        }
        report_verdicts(&verdicts, section, &proposed_budgets, &measured_once)
    }

    /// The changes since `before` that a second measure of their tests
    /// confirms, in the same direction - the only ones printed: comparing
    /// hundreds of phases flags a few by chance, and a machine's state
    /// drifts.
    fn persistent_changes(
        &mut self,
        report: &BenchmarkReport,
        before: &BenchmarkReport,
        identities: &BTreeMap<String, TestIdentity>,
    ) -> Result<Vec<Change>> {
        let first = report.changes_since(before)?;
        if first.is_empty() {
            return Ok(first);
        }
        println!("Measuring the {} flagged phases again...", first.len());
        let flagged: Vec<&TestIdentity> = first
            .iter()
            .filter_map(|change| identities.get(&change.test))
            .collect();
        let again: Vec<TestDef> = all_tests()?
            .into_iter()
            .filter(|test| flagged.contains(&&TestIdentity::of(test)))
            .collect();
        let second = BenchmarkReport {
            tests: self.measure_all(again).tests,
            ..report.clone()
        }
        .changes_since(before)?;
        Ok(first
            .into_iter()
            .filter(|change| {
                second.iter().any(|confirmed| {
                    confirmed.test == change.test
                        && confirmed.phase == change.phase
                        && confirmed.comparison.relative_change.signum()
                            == change.comparison.relative_change.signum()
                })
            })
            .collect())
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
                let (module, output) = compile_source(&self.tasks, &test, node, &label)?;
                Ok::<_, utils::Error>((module, output, started.elapsed()))
            })();
            for (index, variant) in test.variants.iter().enumerate() {
                let label = test.display_name(source_name.as_deref(), index, None);
                let measurements = match &compiled {
                    Ok((module, output, compile)) => {
                        if !self.driver_warmed_up {
                            let _ = self.measure_variant(module, *output, variant, *compile);
                            self.driver_warmed_up = true;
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
        let mut counts = FrameCounts::default();

        self.runtime.clear_caches();
        let heap_at_start = crate::ALLOCATOR.reset_peak();
        let started = Instant::now();
        let mut simulation = self.runtime.instantiate(module.clone())?;
        let instantiate = started.elapsed();
        let (cold, cold_gpu) = self.timed_frame(
            &mut simulation,
            &mut blackboard,
            render_size,
            &mut profiler,
            &mut counts,
        )?;

        // Instantiation included: it warms the constant ops, which a frame
        // then finds done.
        let mut warm_simulation = None;
        let (warm, warm_gpu) = self.sample_until_precise(|bench| {
            bench.runtime.keep_only_device_objects_in_cache();
            let started = Instant::now();
            let mut simulation = bench.runtime.instantiate(module.clone())?;
            let instantiated = started.elapsed();
            let (frame, gpu) = bench.timed_frame(
                &mut simulation,
                &mut blackboard,
                render_size,
                &mut profiler,
                &mut counts,
            )?;
            warm_simulation = Some(simulation);
            Ok((instantiated + frame, gpu))
        })?;

        let mut simulation = warm_simulation.unwrap_or(simulation);
        let mut steady_counts = FrameCounts::default();
        let (steady, steady_gpu) = self.sample_until_precise(|bench| {
            bench.timed_frame(
                &mut simulation,
                &mut blackboard,
                render_size,
                &mut profiler,
                &mut steady_counts,
            )
        })?;
        let gpu_report = self.runtime.gpu_resource_report();
        let memory = MemoryMeasurements {
            heap_peak_bytes: crate::ALLOCATOR
                .counts()
                .peak_bytes
                .saturating_sub(heap_at_start) as u64,
            allocations_per_steady_frame: steady_counts.allocations as f64
                / steady.len().max(1) as f64,
            tracked_vram_peak_bytes: counts
                .tracked_vram_peak_bytes
                .max(steady_counts.tracked_vram_peak_bytes),
            gpu_allocated_bytes: gpu_report.allocated_bytes,
            gpu_reserved_bytes: gpu_report.reserved_bytes,
            resident_bytes: resident_bytes(),
        };

        Ok(TestMeasurements {
            compile: Measurement::from_samples(&[compile], &[]),
            instantiate: Measurement::from_samples(&[instantiate], &[]),
            cold_first_frame: Measurement::from_samples(
                &[cold],
                &cold_gpu.into_iter().collect::<Vec<_>>(),
            ),
            warm_first_frame: Measurement::from_samples(&warm, &warm_gpu),
            steady_frame: Measurement::from_samples(&steady, &steady_gpu),
            memory,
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
        counts: &mut FrameCounts,
    ) -> Result<(Duration, Option<Duration>)> {
        let allocations_before = crate::ALLOCATOR.counts().allocations;
        let started = Instant::now();
        advance(
            &mut self.runtime,
            simulation,
            blackboard,
            render_size,
            Some(profiler),
        )?;
        self.runtime.wait_until_idle()?;
        let took = started.elapsed();
        counts.allocations += crate::ALLOCATOR.counts().allocations - allocations_before;
        counts.tracked_vram_peak_bytes = counts
            .tracked_vram_peak_bytes
            .max(self.runtime.cache_bytes_in_use().vram);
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

    /// Samples `measure` until the median is known to `MEDIAN_PRECISION` -
    /// from 5 to 200 samples - or the phase's time limit runs out after 5.
    fn sample_until_precise(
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
            let milliseconds = in_milliseconds(&samples);
            let center = median(&milliseconds).unwrap_or(0.0);
            let is_precise = median_interval(&milliseconds)
                .is_some_and(|interval| interval.relative_half_width(center) <= MEDIAN_PRECISION);
            if is_precise || self.memory_only || started.elapsed() >= self.phase_time_limit {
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
    let memory = &measurements.memory;
    let megabytes = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
    println!(
        "  compile {:>8.2}  cold {:>8.2}  warm {}  steady {}  ms  heap {:>6.1}  vram {:>6.1}  MB  {:>6.1} allocs/frame  {label}",
        measurements.compile.median_in_milliseconds,
        measurements.cold_first_frame.median_in_milliseconds,
        cell(&measurements.warm_first_frame),
        cell(&measurements.steady_frame),
        megabytes(memory.heap_peak_bytes),
        megabytes(memory.tracked_vram_peak_bytes),
        memory.allocations_per_steady_frame,
    );
}

fn print_changes(changes: &[Change], since: &str) {
    if changes.is_empty() {
        println!("No significant change since {since}.");
        return;
    }
    println!(
        "Changes since {since} (p < {SIGNIFICANCE_P_VALUE}, at least {}% and {SMALLEST_CHANGE_IN_MILLISECONDS} ms):",
        SMALLEST_RELATIVE_CHANGE * 100.0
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
}
