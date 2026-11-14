//! The suite's budgets (`budgets.toml`), group by group: the totals of its
//! tests' memory, verified by `--memory-only` in a debug build as CI runs it,
//! and of their timings, verified by an optimized `cargo bench
//! --verify-budgets` on the machine that recorded them (`src/tests/README.md`,
//! `234-Tests Benchmark.md`).

use super::Bench;
use super::measure::MeasuredRun;
use crate::Result;
use benchmark::{
    Budget, Budgets, BuildProfile, MachineInfo, MetricVerdict, Phase, TestMeasurements, Verdict,
    spread_tolerance,
};
use colored::Colorize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use utils::{ResultExt, user_error};

pub(super) const BUDGETS_FILE: &str = "budgets.toml";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Metrics {
    Memory,
    Timings,
}

/// One budgeted metric: its name in `budgets.toml`, what a test's value of
/// it is, and how far above its budget a total may land.
struct Metric {
    name: &'static str,
    value: MetricValue,
}

enum MetricValue {
    /// A memory number, allowed this far above its budget, relative.
    Memory {
        of_test: fn(&TestMeasurements) -> f64,
        tolerance: f64,
    },
    /// A phase's median, allowed as far above as its samples spread
    /// (`spread_tolerance`).
    Median(Phase),
    /// A phase measured once per test: no spread to go by, so a fixed
    /// tolerance, relative.
    MeasuredOnce { phase: Phase, tolerance: f64 },
}

impl Metrics {
    /// Where its numbers mean something. Memory depends on the OS, on the GPU
    /// backend (wgpu's own allocations differ) and on the build profile (debug
    /// allocates where optimized code doesn't); timings on the machine.
    pub(super) fn section(self, machine: &MachineInfo, build_profile: BuildProfile) -> String {
        match self {
            Self::Memory => format!(
                "memory {} {} {build_profile}",
                std::env::consts::OS,
                machine.gpu_backend
            ),
            Self::Timings => format!("timings {} | {build_profile}", machine.identity()),
        }
    }

    fn metrics(self) -> [Metric; 3] {
        match self {
            Self::Memory => [
                Metric {
                    name: "heap_peak_bytes",
                    value: MetricValue::Memory {
                        of_test: |test| test.memory.heap_peak_bytes as f64,
                        // Background threads allocate a little, whenever.
                        tolerance: 0.10,
                    },
                },
                Metric {
                    name: "allocations_per_steady_frame",
                    value: MetricValue::Memory {
                        of_test: |test| test.memory.allocations_per_steady_frame,
                        tolerance: 0.10,
                    },
                },
                Metric {
                    name: "tracked_vram_peak_bytes",
                    value: MetricValue::Memory {
                        of_test: |test| test.memory.tracked_vram_peak_bytes as f64,
                        // From the descriptors of what the store made: exact.
                        tolerance: 0.0,
                    },
                },
            ],
            Self::Timings => [
                Metric {
                    name: "cold_first_frame_in_milliseconds",
                    value: MetricValue::MeasuredOnce {
                        phase: Phase::ColdFirstFrame,
                        tolerance: 0.15,
                    },
                },
                Metric {
                    name: "warm_first_frame_in_milliseconds",
                    value: MetricValue::Median(Phase::WarmFirstFrame),
                },
                Metric {
                    name: "steady_frame_in_milliseconds",
                    value: MetricValue::Median(Phase::SteadyFrame),
                },
            ],
        }
    }

    /// A group's totals, metric by metric.
    pub(super) fn totals(self, tests: &[&TestMeasurements]) -> BTreeMap<String, f64> {
        self.budgets(tests)
            .into_iter()
            .map(|(metric, budget)| (metric, budget.value))
            .collect()
    }

    /// A group's totals as budgets, each with the tolerance its noise asks
    /// for.
    pub(super) fn budgets(self, tests: &[&TestMeasurements]) -> BTreeMap<String, Budget> {
        self.metrics()
            .into_iter()
            .map(|metric| {
                let median_total = |phase: Phase| -> f64 {
                    tests
                        .iter()
                        .map(|test| test.phase(phase).median_in_milliseconds)
                        .sum()
                };
                let budget = match metric.value {
                    MetricValue::Memory { of_test, tolerance } => Budget {
                        value: tests.iter().map(|test| of_test(test)).sum(),
                        tolerance,
                    },
                    MetricValue::MeasuredOnce { phase, tolerance } => Budget {
                        value: median_total(phase),
                        tolerance,
                    },
                    MetricValue::Median(phase) => {
                        let value = median_total(phase);
                        Budget {
                            value,
                            tolerance: spread_tolerance(
                                value,
                                tests
                                    .iter()
                                    .map(|test| test.phase(phase).mad_in_milliseconds),
                            ),
                        }
                    }
                };
                (metric.name.to_owned(), budget)
            })
            .collect()
    }
}

/// Records the totals of `groups` as their budgets in `section`.
pub(super) fn record_budgets(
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

/// Prints each budget over or lowerable, and the budgets proposed for the
/// groups that have none; fails when one is over. `measured_once` are the
/// groups whose second measure failed.
fn report_verdicts(
    verdicts: &[MetricVerdict],
    section: &str,
    proposed_budgets: Option<&Budgets>,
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
    if let Some(proposed_budgets) = proposed_budgets {
        // On CI, nobody can run `--update-budgets` on its machine: the table
        // to paste is right here.
        println!(
            "No budget yet for some groups in section '{section}': `--update-budgets` records them, or add to {BUDGETS_FILE}:\n{}",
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

fn read_budgets() -> Result<Budgets> {
    match utils::read_file(Path::new(BUDGETS_FILE))? {
        Some(bytes) => Budgets::from_toml(&String::from_utf8_lossy(&bytes))
            .with_context(|| format!("reading {BUDGETS_FILE}")),
        None => Ok(Budgets::default()),
    }
}

impl Bench {
    /// Verifies the totals of `groups` against their budgets in `section`,
    /// measuring a group over budget again before failing it: only a
    /// regression that persists fails.
    pub(super) fn verify_budgets(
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
        let groups_with = |verdicts: &[MetricVerdict], is_wanted: fn(&Verdict) -> bool| {
            verdicts
                .iter()
                .filter(|verdict| is_wanted(&verdict.verdict))
                .map(|verdict| verdict.group.clone())
                .collect::<BTreeSet<String>>()
        };
        let over_groups = groups_with(&verdicts, |verdict| matches!(verdict, Verdict::Over(_)));
        let mut measured_once = BTreeSet::new();
        if !over_groups.is_empty() {
            println!(
                "Measuring the {} groups over budget again...",
                over_groups.len()
            );
            let second =
                self.measure_again(|identity| over_groups.contains(&identity.group_path))?;
            for group in &over_groups {
                if second.failed_groups.contains(group) {
                    measured_once.insert(group.clone());
                    continue;
                }
                verdicts.retain(|verdict| &verdict.group != group);
                verdicts.extend(verdicts_of(&second, group));
            }
        }
        let unbudgeted_groups = groups_with(&verdicts, |verdict| *verdict == Verdict::Unbudgeted);
        let proposed_budgets = (!unbudgeted_groups.is_empty()).then(|| {
            let mut proposed = Budgets::default();
            for group in &unbudgeted_groups {
                proposed.set_group(section, group, metrics.budgets(&run.tests_of(group)));
            }
            proposed
        });
        report_verdicts(
            &verdicts,
            section,
            proposed_budgets.as_ref(),
            &measured_once,
        )
    }
}
