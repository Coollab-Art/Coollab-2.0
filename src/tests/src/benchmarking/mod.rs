//! `cargo bench -p tests`: every test timed, phase by phase - its compile, its
//! instantiation and its cold first frame once, its warm first frame (a store
//! holding only device objects: everything that computes runs, nothing
//! compiles) and its steady frames until their median is known - with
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
    BenchmarkReport, BudgetAction, BudgetArgs, BudgetKind, BuildProfile, Change, CountingAllocator,
    MachineInfo, SIGNIFICANCE_P_VALUE, ScopeOutputs, SMALLEST_CHANGE_IN_MILLISECONDS, SMALLEST_RELATIVE_CHANGE,
    read_report, record_budgets, verify_timings_reliable,
};
use budgets::{BUDGETS_FILE, group_budgets};
use clap::Parser;
use colored::Colorize;
use machine_info::PowerState;
use measure::TestIdentity;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use utils::ResultExt;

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
    #[arg(
        long,
        value_name = "OTHER",
        conflicts_with_all = ["compare", "memory_only", "verify_budgets", "update_budgets"]
    )]
    ab: Option<PathBuf>,

    /// How long one phase of one test may keep sampling, in seconds, when its
    /// median is not known precisely enough yet
    #[arg(
        long = "phase-time-limit",
        value_name = "SECONDS",
        default_value_t = 2.0
    )]
    phase_time_limit_in_seconds: f64,

    /// Each group's totals against `budgets.toml`, a group that fully ran.
    /// `--memory-only` also skips the profiler and the dry run
    #[command(flatten)]
    budgets: BudgetArgs,

    /// Recording scopes costs a little: the timings of a run with these
    /// flags are not comparable with one without
    #[command(flatten)]
    scopes: ScopeOutputs,

    /// Passed by `cargo bench`; nothing to do with it.
    #[arg(long, hide = true)]
    bench: bool,
}

/// `cargo bench -p tests`, its heap counted by `allocator`, which its binary
/// installs.
pub fn run_benchmark(allocator: &'static CountingAllocator) -> ExitCode {
    exit_code(run(allocator).map(|()| ExitCode::SUCCESS))
}

fn run(allocator: &'static CountingAllocator) -> Result<()> {
    let mut cli = BenchCli::parse();
    move_to_crate_root(&mut [
        &mut cli.out,
        &mut cli.compare,
        &mut cli.ab,
        &mut cli.scopes.scope_timings_out,
        &mut cli.scopes.trace_out,
    ])?;
    // Read before measuring, so a wrong path fails at once, not minutes later.
    let baseline: Option<BenchmarkReport> = cli.compare.as_deref().map(read_report).transpose()?;
    let phase_time_limit = Duration::from_secs_f64(cli.phase_time_limit_in_seconds);
    if let Some(other) = &cli.ab {
        return run_ab(other, &cli.filters, phase_time_limit);
    }
    let (kind, budget_action) = (cli.budgets.kind(), cli.budgets.action());
    let memory_only = cli.budgets.memory_only;
    let power = PowerState::of_this_machine();
    if kind == BudgetKind::Timings {
        verify_timings_reliable(power, budget_action)?;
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
        memory_only,
        driver_warmed_up: memory_only,
    };
    // Profiled for the GPU's time, where the device has timestamps; memory
    // alone wants no profiler allocating in its frames.
    bench.is_profiled = !memory_only && bench.machine.runtime.has_gpu_timestamps();
    let machine = MachineInfo::of_this_machine(&bench.machine.runtime.gpu().adapter.get_info())?;
    println!(
        "GPU: {} ({}), CPU: {}",
        machine.gpu, machine.gpu_backend, machine.cpu
    );
    let build_profile = BuildProfile::of_this_build();
    let section = kind.section(&machine, build_profile);

    let scope_recording = cli.scopes.start_recording()?;
    let run = bench.measure_all(tests);
    if let Some(recording) = scope_recording {
        cli.scopes.write(recording)?;
    }
    let groups: Vec<&String> = complete_groups
        .iter()
        .filter(|group| !run.failed_groups.contains(*group))
        .collect();
    // Before the report takes the measurements; a budget over doesn't keep
    // the report from being written and compared.
    let budgets_outcome = match budget_action {
        BudgetAction::None => Ok(()),
        BudgetAction::Record => record_budgets(
            Path::new(BUDGETS_FILE),
            &section,
            &group_budgets(kind, &groups, &run),
        ),
        BudgetAction::Verify => bench.verify_budgets(kind, &section, &groups, &run),
    };
    let report = BenchmarkReport {
        machine,
        build_profile,
        power,
        tests: run.tests,
    };
    let reported = bench.write_and_compare(&report, &run.identities, &cli, baseline.as_ref());
    bench.machine.tasks.shutdown();
    budgets_outcome.and(reported)
}

fn count_by_group(tests: &[TestDef]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for test in tests {
        *counts.entry(test.group_path()).or_default() += 1;
    }
    counts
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
    /// `baseline`, read from `--compare`.
    fn write_and_compare(
        &mut self,
        report: &BenchmarkReport,
        identities: &BTreeMap<String, TestIdentity>,
        cli: &BenchCli,
        baseline: Option<&BenchmarkReport>,
    ) -> Result<()> {
        if let Some(path) = &cli.out {
            let json = serde_json::to_string_pretty(report)
                .internal_context("a benchmark report serializes")?;
            write_output(path, json.as_bytes())?;
            println!("Samples written to {}", path.display());
        }
        if let (Some(path), Some(before)) = (&cli.compare, baseline) {
            if let Some(reason) = before.power.throttling_reason() {
                println!(
                    "{}",
                    format!("The baseline may have been throttled: {reason}.").yellow()
                );
            }
            let changes = self.persistent_changes(report, before, identities)?;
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
