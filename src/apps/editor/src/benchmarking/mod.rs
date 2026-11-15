//! `cargo bench -p editor`: what the editor's own work costs, scenario by
//! scenario - startup, an idle frame over a large graph, a frame of each
//! gesture - run headless in a `TestEditor`, each action sampled until its
//! median is known, with the heap it took. Every sample goes to `--out` and
//! is compared against `--compare`; each scenario's numbers can be verified
//! against `budgets.toml` (`guidelines/profiling.md`). Why it is shaped so:
//! `238-Editor Frame Times and Bench.md`.

mod sampler;
mod scenarios;

use crate::test_harness::shared_gpu;
use benchmark::{
    Budget, BudgetAction, BudgetArgs, BudgetKind, BuildProfile, CountingAllocator, GroupBudgets,
    MEMORY_TOLERANCE, MachineInfo, ScenarioMeasurements, ScenarioReport, ScopeOutputs, read_report,
    record_budgets, spread_tolerance, verify_budgets, verify_timings_reliable,
};
use clap::Parser;
use machine_info::PowerState;
use sampler::Sampler;
use scenarios::{SCENARIOS, Scenario};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use utils::{Result, ResultExt, user_error};

/// Next to the editor's `Cargo.toml`, where `cargo bench` runs the bench.
const BUDGETS_FILE: &str = "budgets.toml";

/// The editor's own costs, scenario by scenario. Paths are relative to the
/// editor's folder, where `cargo bench` runs it.
#[derive(Parser)]
struct BenchCli {
    /// Run only the scenarios whose name contains TEXT
    #[arg(long, value_name = "TEXT")]
    scenario: Option<String>,

    /// Write every sample to FILE, as JSON, for a later `--compare`
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,

    /// Compare against a run saved with `--out`: prints the scenarios that
    /// changed significantly. Only from the same machine and build profile
    #[arg(long, value_name = "FILE")]
    compare: Option<PathBuf>,

    /// How long one scenario may keep sampling, in seconds, when its median
    /// is not known precisely enough yet
    #[arg(long = "time-limit", value_name = "SECONDS", default_value_t = 3.0)]
    time_limit_in_seconds: f64,

    /// Each scenario's numbers against `budgets.toml`
    #[command(flatten)]
    budgets: BudgetArgs,

    /// Recording scopes costs a little: the timings of a run with these
    /// flags are not comparable with one without
    #[command(flatten)]
    scopes: ScopeOutputs,

    /// The tests bench's filter: one `cargo bench --workspace` passes the
    /// same arguments to both benches. This one has no groups
    #[arg(long, hide = true, value_name = "PATTERN")]
    ignore_group: Vec<String>,

    /// Passed by `cargo bench`; nothing to do with it.
    #[arg(long, hide = true)]
    bench: bool,
}

/// `cargo bench -p editor`, its heap counted by `allocator`, which its
/// binary installs.
pub fn run_benchmark(allocator: &'static CountingAllocator) -> ExitCode {
    match run(allocator) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("ERROR: {}", error.details());
            ExitCode::FAILURE
        }
    }
}

fn run(allocator: &'static CountingAllocator) -> Result<()> {
    let cli = BenchCli::parse();
    let (kind, action) = (cli.budgets.kind(), cli.budgets.action());
    if cfg!(feature = "dhat-heap") && action != BudgetAction::None {
        return Err(
            user_error!("budgets are neither verified nor recorded under `dhat-heap`")
                .fix("its allocator counts in place of ours: run without the feature"),
        );
    }
    // Read before measuring, so a wrong path fails at once, not minutes later.
    let baseline: Option<ScenarioReport> = cli.compare.as_deref().map(read_report).transpose()?;
    let power = PowerState::of_this_machine();
    if kind == BudgetKind::Timings {
        verify_timings_reliable(power, action)?;
    }
    let (adapter, _, _) = shared_gpu();
    let machine = MachineInfo::of_this_machine(&adapter.get_info())?;
    let build_profile = BuildProfile::of_this_build();
    let scenarios: Vec<&Scenario> = SCENARIOS
        .iter()
        .filter(|(name, _)| cli.scenario.as_ref().is_none_or(|text| name.contains(text)))
        .collect();
    if scenarios.is_empty() {
        let names: Vec<&str> = SCENARIOS.iter().map(|(name, _)| *name).collect();
        return Err(user_error!("no scenario matches the filter")
            .fix(format!("pick among: {}", names.join(", "))));
    }
    let sampler = Sampler::new(
        allocator,
        Duration::from_secs_f64(cli.time_limit_in_seconds),
        cli.budgets.memory_only,
    );
    println!(
        "{:<30} {:>12} {:>12} {:>14} {:>16}",
        "scenario", "median (ms)", "p95 (ms)", "heap peak (MiB)", "allocations/run"
    );
    let scope_recording = cli.scopes.start_recording()?;
    let scenarios_measured = measure(&sampler, &scenarios)?;
    if let Some(recording) = scope_recording {
        cli.scopes.write(recording)?;
    }
    let report = ScenarioReport {
        machine,
        build_profile,
        power,
        scenarios: scenarios_measured,
    };
    if let Some(path) = &cli.out {
        write_report(&report, path)?;
    }
    if let (Some(path), Some(baseline)) = (&cli.compare, &baseline) {
        print_changes(&report, baseline, path)?;
    }
    let section = kind.section(&report.machine, build_profile);
    let measured = scenario_budgets(kind, &report.scenarios);
    match action {
        BudgetAction::None => Ok(()),
        BudgetAction::Record => record_budgets(Path::new(BUDGETS_FILE), &section, &measured),
        BudgetAction::Verify => {
            verify_budgets(Path::new(BUDGETS_FILE), &section, &measured, |over| {
                let again: Vec<&Scenario> = scenarios
                    .iter()
                    .copied()
                    .filter(|(name, _)| over.contains(*name))
                    .collect();
                let second = measure(&sampler, &again)?;
                // A scenario either measures or fails the run: none is
                // left measured once.
                Ok((scenario_budgets(kind, &second), BTreeSet::new()))
            })
        }
    }
}

fn measure(
    sampler: &Sampler,
    scenarios: &[&Scenario],
) -> Result<BTreeMap<String, ScenarioMeasurements>> {
    let mut measured = BTreeMap::new();
    for (name, scenario) in scenarios {
        let measurements = scenario(sampler).with_context(|| format!("measuring {name}"))?;
        println!(
            "{name:<30} {:>12.3} {:>12.3} {:>14.2} {:>16.1}",
            measurements.time.median_in_milliseconds,
            measurements.time.p95_in_milliseconds,
            utils::in_mebibytes(measurements.heap_peak_bytes),
            measurements.allocations_per_sample
        );
        measured.insert((*name).to_owned(), measurements);
    }
    Ok(measured)
}

fn write_report(report: &ScenarioReport, path: &Path) -> Result<()> {
    let json = serde_json::to_string_pretty(report)
        .internal_context("a scenario report does not serialize")?;
    utils::write_atomically(path, json.as_bytes())?;
    println!("Samples written to {}", path.display());
    Ok(())
}

fn print_changes(report: &ScenarioReport, before: &ScenarioReport, path: &Path) -> Result<()> {
    let changes = report.changes_since(before)?;
    if changes.is_empty() {
        println!("No significant change since {}.", path.display());
    }
    for change in changes {
        println!(
            "  {}: {:+.1}% (p = {:.4})",
            change.scenario,
            change.comparison.relative_change * 100.0,
            change.comparison.p_value
        );
    }
    Ok(())
}

/// Each scenario's numbers of `kind`, as budgets.
fn scenario_budgets(
    kind: BudgetKind,
    scenarios: &BTreeMap<String, ScenarioMeasurements>,
) -> GroupBudgets {
    scenarios
        .iter()
        .map(|(scenario, measured)| (scenario.clone(), budgets_of(kind, measured)))
        .collect()
}

fn budgets_of(kind: BudgetKind, measured: &ScenarioMeasurements) -> BTreeMap<String, Budget> {
    match kind {
        BudgetKind::Memory => BTreeMap::from([
            (
                "heap_peak_bytes".to_owned(),
                Budget {
                    value: measured.heap_peak_bytes as f64,
                    tolerance: MEMORY_TOLERANCE,
                },
            ),
            (
                "allocations_per_sample".to_owned(),
                Budget {
                    value: measured.allocations_per_sample,
                    tolerance: MEMORY_TOLERANCE,
                },
            ),
        ]),
        BudgetKind::Timings => {
            let median = measured.time.median_in_milliseconds;
            BTreeMap::from([(
                "median_in_milliseconds".to_owned(),
                Budget {
                    value: median,
                    tolerance: spread_tolerance(
                        median,
                        std::iter::once(measured.time.mad_in_milliseconds),
                    ),
                },
            )])
        }
    }
}
