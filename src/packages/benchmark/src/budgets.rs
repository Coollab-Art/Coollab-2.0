//! A stored baseline per metric, with a tolerance, so growth over versions is
//! a deliberate act - `--update-budgets`, with its reason in the commit
//! message - never drift nobody noticed.

use crate::{BuildProfile, MachineInfo};
use colored::Colorize;
use machine_info::PowerState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use utils::{Result, ResultExt, user_error};

/// A metric more than this far below its budget can lower it: headroom an
/// optimization freed would otherwise absorb later growth.
const RATCHET: f64 = 0.10;

/// By section (where the numbers mean something: a platform for memory, a
/// machine for timings), then by group, then by metric.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Budgets {
    sections: BTreeMap<String, BTreeMap<String, BTreeMap<String, Budget>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    pub value: f64,
    /// How far above `value` a measure may land, relative: 0 for an exact
    /// metric.
    pub tolerance: f64,
}

/// One metric of one group, measured against its budget.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricVerdict {
    pub group: String,
    pub metric: String,
    pub measured: f64,
    pub verdict: Verdict,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    Within,
    Over(Budget),
    /// Within, and so far below that the budget can come down to the measure.
    Lowerable(Budget),
    /// No budget recorded for it in this section yet.
    Unbudgeted,
}

/// A tolerance from the noise the measures showed: three times their
/// deviations combined in quadrature, relative to `total`, never under 5%.
pub fn spread_tolerance(total: f64, deviations: impl Iterator<Item = f64>) -> f64 {
    let spread = deviations
        .map(|deviation| deviation.powi(2))
        .sum::<f64>()
        .sqrt();
    let tolerance = if total > 0.0 {
        3.0 * spread / total
    } else {
        0.0
    };
    tolerance.max(0.05)
}

impl Budgets {
    /// Each metric of `group` measured against this section's budget.
    pub fn verdicts(
        &self,
        section: &str,
        group: &str,
        measured: &BTreeMap<String, f64>,
    ) -> Vec<MetricVerdict> {
        let budgets = self
            .sections
            .get(section)
            .and_then(|groups| groups.get(group));
        measured
            .iter()
            .map(|(metric, &measured)| {
                let verdict = match budgets.and_then(|metrics| metrics.get(metric)) {
                    None => Verdict::Unbudgeted,
                    Some(&budget) if measured > budget.value * (1.0 + budget.tolerance) => {
                        Verdict::Over(budget)
                    }
                    Some(&budget) if measured < budget.value * (1.0 - RATCHET) => {
                        Verdict::Lowerable(budget)
                    }
                    Some(_) => Verdict::Within,
                };
                MetricVerdict {
                    group: group.to_owned(),
                    metric: metric.clone(),
                    measured,
                    verdict,
                }
            })
            .collect()
    }

    pub fn from_toml(text: &str) -> Result<Self> {
        toml::from_str(text).context("the budgets don't parse")
    }

    /// The budgets in `file`, none when it does not exist yet.
    pub fn read(file: &Path) -> Result<Self> {
        match utils::read_file(file)? {
            Some(bytes) => Self::from_toml(&String::from_utf8_lossy(&bytes))
                .with_context(|| format!("reading {}", file.display())),
            None => Ok(Self::default()),
        }
    }

    pub fn write(&self, file: &Path) -> Result<()> {
        utils::write_atomically(file, self.to_toml().as_bytes())
    }

    /// One table per group, one line per metric: a raised budget reads as a
    /// one-line diff.
    pub fn to_toml(&self) -> String {
        let quoted = |key: &str| {
            let is_bare = key
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "_-".contains(character));
            if is_bare {
                key.to_owned()
            } else {
                toml::Value::String(key.to_owned()).to_string()
            }
        };
        let mut text = String::new();
        for (section, groups) in &self.sections {
            for (group, metrics) in groups {
                if !text.is_empty() {
                    text.push('\n');
                }
                text += &format!("[{}.{}]\n", quoted(section), quoted(group));
                for (metric, budget) in metrics {
                    // As TOML spells them, a NaN or an infinity included.
                    let float = |value: f64| toml::Value::Float(value).to_string();
                    text += &format!(
                        "{} = {{ value = {}, tolerance = {} }}\n",
                        quoted(metric),
                        float(budget.value),
                        float(budget.tolerance)
                    );
                }
            }
        }
        text
    }

    /// Replaces `group`'s budgets in `section`: a metric no longer measured
    /// goes with them.
    pub fn set_group(&mut self, section: &str, group: &str, budgets: BTreeMap<String, Budget>) {
        self.sections
            .entry(section.to_owned())
            .or_default()
            .insert(group.to_owned(), budgets);
    }
}

/// Where memory numbers mean something: they depend on the OS, on the GPU
/// backend (wgpu's own allocations differ) and on the build profile (debug
/// allocates where optimized code doesn't).
pub fn memory_budget_section(machine: &MachineInfo, build_profile: BuildProfile) -> String {
    format!(
        "memory {} {} {build_profile}",
        std::env::consts::OS,
        machine.gpu_backend
    )
}

/// Where timings mean something: the machine they were measured on.
pub fn timing_budget_section(machine: &MachineInfo, build_profile: BuildProfile) -> String {
    format!("timings {} | {build_profile}", machine.identity())
}

/// Warns that timings measured now will be noisy, or refuses to verify or
/// record timing budgets with them (`with_budgets`).
#[expect(clippy::print_stdout, reason = "a bench's report, to its terminal")]
pub fn warn_of_unreliable_timings(power: PowerState, with_budgets: bool) -> Result<()> {
    if let Some(reason) = power.throttling_reason() {
        if with_budgets {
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

/// Prints each budget over or lowerable, and the budgets proposed for the
/// groups that have none; fails when one is over. `measured_once` are the
/// groups whose second measure failed.
#[expect(clippy::print_stdout, reason = "a bench's report, to its terminal")]
pub fn report_verdicts(
    verdicts: &[MetricVerdict],
    section: &str,
    proposed_budgets: Option<&Budgets>,
    measured_once: &BTreeSet<String>,
    budgets_file: &Path,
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
            "No budget yet for some groups in section '{section}': `--update-budgets` records them, or add to {}:\n{}",
            budgets_file.display(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_measure_is_over_only_past_its_tolerance_and_lowerable_past_the_ratchet() {
        let mut budgets = Budgets::default();
        budgets.set_group(
            "windows",
            "graph/atomic",
            BTreeMap::from([
                (
                    "exact".to_owned(),
                    Budget {
                        value: 100.0,
                        tolerance: 0.0,
                    },
                ),
                (
                    "noisy".to_owned(),
                    Budget {
                        value: 100.0,
                        tolerance: 0.1,
                    },
                ),
            ]),
        );
        let verdict = |metric: &str, measured: f64| {
            budgets.verdicts(
                "windows",
                "graph/atomic",
                &BTreeMap::from([(metric.to_owned(), measured)]),
            )[0]
            .verdict
        };
        assert!(matches!(verdict("exact", 101.0), Verdict::Over(_)));
        assert_eq!(verdict("noisy", 109.0), Verdict::Within);
        assert!(matches!(verdict("noisy", 111.0), Verdict::Over(_)));
        assert_eq!(verdict("exact", 95.0), Verdict::Within);
        assert!(matches!(verdict("exact", 89.0), Verdict::Lowerable(_)));
        assert_eq!(verdict("unknown", 1.0), Verdict::Unbudgeted);
        assert_eq!(
            Budgets::from_toml(&budgets.to_toml()).unwrap().sections,
            budgets.sections
        );
        assert_eq!(
            budgets.verdicts(
                "linux",
                "graph/atomic",
                &BTreeMap::from([("exact".to_owned(), 1.0)])
            )[0]
            .verdict,
            Verdict::Unbudgeted
        );
    }
}
