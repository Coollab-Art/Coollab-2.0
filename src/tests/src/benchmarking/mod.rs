//! `cargo bench -p tests`: every test timed, phase by phase - its compile, its
//! instantiation and its cold first frame once, its warm first frame (a store
//! holding only device objects: everything that computes runs, nothing
//! compiles) and its steady frames until their median is known to 2% - with
//! every sample written to `--out` and compared against `--compare`
//! (`guidelines/profiling.md`). Each group's totals can be checked against
//! `budgets.toml`. Why these phases: `234-Tests Benchmark.md`.

mod ab;
mod budgets;
mod measure;

use crate::all_tests_to_run::{Filters, all_tests, tests_to_run};
use crate::run_tests::Machine;
use crate::test_definition::TestDef;
use crate::{Result, exit_code, move_to_crate_root, write_output};
use ab::run_ab;
use benchmark::{
    BenchmarkReport, BuildProfile, Change, CountingAllocator, MachineInfo, SIGNIFICANCE_P_VALUE,
    SMALLEST_CHANGE_IN_MILLISECONDS, SMALLEST_RELATIVE_CHANGE,
};
use budgets::{Metrics, record_budgets};
use clap::Parser;
use colored::Colorize;
use machine_info::PowerState;
use measure::TestIdentity;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use utils::{ResultExt, user_error};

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
    #[arg(
        long = "phase-time-limit",
        value_name = "SECONDS",
        default_value_t = 2.0
    )]
    phase_time_limit_in_seconds: f64,

    /// Measure memory only - no timing repetitions, no profiler, no dry run -
    /// and verify each group's memory against its budget: what CI runs, in
    /// debug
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

/// `cargo bench -p tests`, its heap counted by `allocator`, which its binary
/// installs.
pub fn run_benchmark(allocator: &'static CountingAllocator) -> ExitCode {
    exit_code(run(allocator).map(|()| ExitCode::SUCCESS))
}

fn run(allocator: &'static CountingAllocator) -> Result<()> {
    let mut cli = BenchCli::parse();
    move_to_crate_root(&mut [&mut cli.out, &mut cli.compare, &mut cli.ab])?;
    let phase_time_limit = Duration::from_secs_f64(cli.phase_time_limit_in_seconds);
    if let Some(other) = &cli.ab {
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
        warn_of_unreliable_timings(power, budget_action)?;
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
        is_profiled: false,
        machine: Machine::new()?,
        allocator,
        phase_time_limit,
        memory_only: cli.memory_only,
        driver_warmed_up: cli.memory_only,
    };
    // Profiled for the GPU's time, where the device has timestamps; memory
    // alone wants no profiler allocating in its frames.
    bench.is_profiled = !cli.memory_only && bench.machine.runtime.has_gpu_timestamps();
    let info = bench.machine.runtime.gpu().adapter.get_info();
    let machine = MachineInfo::of_this_machine(
        info.name.clone(),
        info.backend.to_string(),
        format!("{} {}", info.driver, info.driver_info),
    )?;
    println!(
        "GPU: {} ({}), CPU: {}",
        machine.gpu, machine.gpu_backend, machine.cpu
    );
    let build_profile = BuildProfile::of_this_build();
    let section = metrics.section(&machine, build_profile);

    let run = bench.measure_all(tests);
    let groups: Vec<&String> = complete_groups
        .iter()
        .filter(|group| !run.failed_groups.contains(*group))
        .collect();
    // Before the report takes the measurements; a budget over doesn't keep
    // the report from being written and compared.
    let budgets_outcome = match budget_action {
        BudgetAction::None => Ok(()),
        BudgetAction::Record => record_budgets(metrics, &section, &groups, &run),
        BudgetAction::Verify => bench.verify_budgets(metrics, &section, &groups, &run),
    };
    let report = BenchmarkReport {
        machine,
        build_profile,
        power,
        tests: run.tests,
    };
    let reported = bench.write_and_compare(&report, &run.identities, &cli);
    bench.machine.tasks.shutdown();
    budgets_outcome.and(reported)
}

/// Warns that timings measured now will be noisy, or refuses to verify or
/// record timing budgets with them.
fn warn_of_unreliable_timings(power: PowerState, budget_action: BudgetAction) -> Result<()> {
    if let Some(reason) = power.throttling_reason() {
        if budget_action != BudgetAction::None {
            return Err(
                user_error!("timing budgets are neither verified nor recorded: {reason}")
                    .fix("plug the machine in and leave the power-saving mode, then run again"),
            );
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
    Ok(())
}

fn count_by_group(tests: &[TestDef]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for test in tests {
        *counts.entry(test.group_path()).or_default() += 1;
    }
    counts
}

fn read_report(path: &Path) -> Result<BenchmarkReport> {
    let json = std::fs::read_to_string(path)
        .with_context(|| format!("reading the benchmark report {}", path.display()))?;
    serde_json::from_str(&json)
        .with_context(|| format!("{} is no benchmark report", path.display()))
}

/// What the benchmark runs on.
struct Bench {
    machine: Machine,
    allocator: &'static CountingAllocator,
    phase_time_limit: Duration,
    /// Every repeated phase takes its minimum of samples, and there is no
    /// dry run: only the memory numbers matter.
    memory_only: bool,
    /// Whether a frame records an `OpProfiler`, for the GPU's time.
    is_profiled: bool,
    /// The driver's first compiles in a process are slower than any after:
    /// the first test's cold frame runs once, discarded, so "cold" means cold
    /// for us, not for the driver.
    driver_warmed_up: bool,
}

impl Bench {
    /// Writes `report` where `--out` says, and prints what changed since
    /// `--compare`.
    fn write_and_compare(
        &mut self,
        report: &BenchmarkReport,
        identities: &BTreeMap<String, TestIdentity>,
        cli: &BenchCli,
    ) -> Result<()> {
        if let Some(path) = &cli.out {
            let json = serde_json::to_string_pretty(report)
                .internal_context("a benchmark report serializes")?;
            write_output(path, json.as_bytes())?;
            println!("Samples written to {}", path.display());
        }
        if let Some(path) = &cli.compare {
            let before = read_report(path)?;
            if let Some(reason) = before.power.throttling_reason() {
                println!(
                    "{}",
                    format!("The baseline may have been throttled: {reason}.").yellow()
                );
            }
            let changes = self.persistent_changes(report, &before, identities)?;
            print_changes(&changes, &path.display().to_string());
        }
        Ok(())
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
        let second = BenchmarkReport {
            machine: report.machine.clone(),
            build_profile: report.build_profile,
            power: report.power,
            tests: self
                .measure_again(|identity| flagged.contains(&identity))?
                .tests,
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
