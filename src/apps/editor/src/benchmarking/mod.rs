//! `cargo bench -p editor`: what the editor's own work costs, scenario by
//! scenario - startup, an idle frame over a large graph, a frame of each
//! gesture - run headless in a `TestEditor`, each action sampled until its
//! median is known to 2%, with the heap it took. Every sample goes to
//! `--out` and is compared against `--compare`; each scenario's numbers can
//! be verified against `budgets.toml` (`guidelines/profiling.md`). Why it is
//! shaped so: `238-Editor Frame Times and Bench.md`.

mod sampler;
mod scenarios;

use crate::test_harness::TestEditor;
use benchmark::{
    Budget, Budgets, BuildProfile, CountingAllocator, MachineInfo, MetricVerdict,
    ScenarioMeasurements, ScenarioReport, Verdict, memory_budget_section, report_verdicts,
    spread_tolerance, timing_budget_section, warn_of_unreliable_timings,
};
use clap::Parser;
use machine_info::PowerState;
use sampler::Sampler;
use scenarios::{SCENARIOS, Scenario};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use utils::{OptionExt, Result, ResultExt, user_error};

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
    /// is not known to 2% yet
    #[arg(long = "time-limit", value_name = "SECONDS", default_value_t = 3.0)]
    time_limit_in_seconds: f64,

    /// Measure memory only - a few samples, no warm-up - and verify each
    /// scenario's memory against its budget: what CI runs, in debug
    #[arg(long)]
    memory_only: bool,

    /// Verify each scenario's time against its budget for this machine
    #[arg(long, conflicts_with = "memory_only")]
    verify_budgets: bool,

    /// Record each scenario run as its budget in `budgets.toml`, for this
    /// platform (memory) or this machine (timings). Say why in the commit
    /// message when a budget goes up
    #[arg(long, conflicts_with = "verify_budgets")]
    update_budgets: bool,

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
            println!("{error:?}");
            ExitCode::FAILURE
        }
    }
}

fn run(allocator: &'static CountingAllocator) -> Result<()> {
    let cli = BenchCli::parse();
    if cfg!(feature = "dhat-heap") && (cli.memory_only || cli.verify_budgets || cli.update_budgets)
    {
        return Err(
            user_error!("budgets are neither verified nor recorded under `dhat-heap`")
                .fix("its allocator counts in place of ours: run without the feature"),
        );
    }
    let power = PowerState::of_this_machine();
    if !cli.memory_only {
        warn_of_unreliable_timings(power, cli.verify_budgets || cli.update_budgets)?;
    }
    let machine = machine_info()?;
    let build_profile = BuildProfile::of_this_build();
    let scenarios: Vec<&Scenario> = SCENARIOS
        .iter()
        .filter(|(name, _)| cli.scenario.as_ref().is_none_or(|text| name.contains(text)))
        .collect();
    if scenarios.is_empty() {
        return Err(user_error!("no scenario matches the filter")
            .fix(format!("pick among: {}", scenario_names().join(", "))));
    }
    let mut sampler = Sampler::new(
        allocator,
        Duration::from_secs_f64(cli.time_limit_in_seconds),
        cli.memory_only,
    );
    println!(
        "{:<30} {:>12} {:>12} {:>14} {:>16}",
        "scenario", "median (ms)", "p95 (ms)", "heap peak (MiB)", "allocations/run"
    );
    let report = ScenarioReport {
        machine,
        build_profile,
        power,
        scenarios: measure(&mut sampler, &scenarios)?,
    };
    if let Some(path) = &cli.out {
        let json = serde_json::to_string_pretty(&report)
            .internal_context("a scenario report serializes")?;
        utils::write_atomically(path, json.as_bytes())?;
        println!("Samples written to {}", path.display());
    }
    if let Some(path) = &cli.compare {
        print_changes(&report, path)?;
    }
    let (section, metrics) = if cli.memory_only {
        (
            memory_budget_section(&report.machine, build_profile),
            Metrics::Memory,
        )
    } else {
        (
            timing_budget_section(&report.machine, build_profile),
            Metrics::Timings,
        )
    };
    if cli.update_budgets {
        let mut budgets = Budgets::read(Path::new(BUDGETS_FILE))?;
        for (scenario, measured) in &report.scenarios {
            budgets.set_group(&section, scenario, metrics.budgets(measured));
        }
        budgets.write(Path::new(BUDGETS_FILE))?;
        println!(
            "Budgets of {} scenarios recorded in {BUDGETS_FILE}, section '{section}'.",
            report.scenarios.len()
        );
    } else if cli.memory_only || cli.verify_budgets {
        verify_budgets(&mut sampler, &scenarios, &report, metrics, &section)?;
    }
    Ok(())
}

fn measure(
    sampler: &mut Sampler,
    scenarios: &[&Scenario],
) -> Result<BTreeMap<String, ScenarioMeasurements>> {
    let mut measured = BTreeMap::new();
    for (name, scenario) in scenarios {
        scenario(sampler);
        let measurements = sampler
            .take_measured()
            .internal_context(format!("the scenario {name} sampled nothing"))?;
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

/// The GPU and the machine the scenarios run on.
fn machine_info() -> Result<MachineInfo> {
    let editor = TestEditor::new();
    let info = editor.runtime().gpu().adapter.get_info();
    MachineInfo::of_this_machine(
        info.name.clone(),
        info.backend.to_string(),
        format!("{} {}", info.driver, info.driver_info),
    )
}

fn print_changes(report: &ScenarioReport, baseline: &Path) -> Result<()> {
    let json = std::fs::read_to_string(baseline)
        .with_context(|| format!("reading the scenario report {}", baseline.display()))?;
    let before: ScenarioReport = serde_json::from_str(&json)
        .with_context(|| format!("{} is no scenario report", baseline.display()))?;
    let changes = report.changes_since(&before)?;
    if changes.is_empty() {
        println!("No significant change since {}.", baseline.display());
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

/// Verifies each scenario against its budget in `section`, measuring a
/// scenario over budget again before failing it: only a regression that
/// persists fails.
fn verify_budgets(
    sampler: &mut Sampler,
    scenarios: &[&Scenario],
    report: &ScenarioReport,
    metrics: Metrics,
    section: &str,
) -> Result<()> {
    let budgets = Budgets::read(Path::new(BUDGETS_FILE))?;
    let verdicts_of = |scenario: &str, measured: &ScenarioMeasurements| {
        budgets.verdicts(section, scenario, &metrics.totals(measured))
    };
    let mut verdicts: Vec<MetricVerdict> = report
        .scenarios
        .iter()
        .flat_map(|(scenario, measured)| verdicts_of(scenario, measured))
        .collect();
    let over: BTreeSet<String> = verdicts
        .iter()
        .filter(|verdict| matches!(verdict.verdict, Verdict::Over(_)))
        .map(|verdict| verdict.group.clone())
        .collect();
    if !over.is_empty() {
        println!(
            "Measuring the {} scenarios over budget again...",
            over.len()
        );
        let again: Vec<&Scenario> = scenarios
            .iter()
            .copied()
            .filter(|(name, _)| over.contains(*name))
            .collect();
        let second = measure(sampler, &again)?;
        verdicts.retain(|verdict| !over.contains(&verdict.group));
        verdicts.extend(
            second
                .iter()
                .flat_map(|(scenario, measured)| verdicts_of(scenario, measured)),
        );
    }
    let unbudgeted: BTreeSet<&String> = verdicts
        .iter()
        .filter(|verdict| verdict.verdict == Verdict::Unbudgeted)
        .map(|verdict| &verdict.group)
        .collect();
    let proposed = (!unbudgeted.is_empty()).then(|| {
        let mut proposed = Budgets::default();
        for scenario in unbudgeted {
            proposed.set_group(
                section,
                scenario,
                metrics.budgets(&report.scenarios[scenario]),
            );
        }
        proposed
    });
    report_verdicts(
        &verdicts,
        section,
        proposed.as_ref(),
        &BTreeSet::new(),
        Path::new(BUDGETS_FILE),
    )
}

/// Which numbers of a scenario a run budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Metrics {
    Memory,
    Timings,
}

impl Metrics {
    fn totals(self, measured: &ScenarioMeasurements) -> BTreeMap<String, f64> {
        self.budgets(measured)
            .into_iter()
            .map(|(metric, budget)| (metric, budget.value))
            .collect()
    }

    fn budgets(self, measured: &ScenarioMeasurements) -> BTreeMap<String, Budget> {
        match self {
            // Background threads allocate a little, whenever.
            Self::Memory => BTreeMap::from([
                (
                    "heap_peak_bytes".to_owned(),
                    Budget {
                        value: measured.heap_peak_bytes as f64,
                        tolerance: 0.10,
                    },
                ),
                (
                    "allocations_per_sample".to_owned(),
                    Budget {
                        value: measured.allocations_per_sample,
                        tolerance: 0.10,
                    },
                ),
            ]),
            Self::Timings => {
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
}

fn scenario_names() -> Vec<&'static str> {
    SCENARIOS.iter().map(|(name, _)| *name).collect()
}
