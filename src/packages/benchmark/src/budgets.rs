//! A stored baseline per metric, with a tolerance, so growth over versions is
//! a deliberate act - `--update-budgets`, with its reason in the commit
//! message - never drift nobody noticed. Memory fails past its tolerance;
//! a timing only reports its drift, and fails past its ceiling: what we call
//! tolerable, written by hand (`293-Timing Ceilings.md`).

use crate::{BuildProfile, MachineInfo, from_workspace_root};
use colored::Colorize;
use machine_info::PowerState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use utils::{Result, ResultExt, user_error};

/// A metric more than this far below its budget can lower it: headroom an
/// optimization freed would otherwise absorb later growth.
const RATCHET: f64 = 0.10;

/// How far above its baseline a timing may land before its drift is
/// reported, relative, at the least: a machine's day-to-day noise stays
/// under it, a regression worth a look does not.
const TIMING_DRIFT: f64 = 0.5;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Budgets {
    /// By group, then by metric: the timing past which a run is slower than
    /// tolerable, on any machine. Written by hand, never recorded.
    #[serde(default)]
    ceilings: BTreeMap<String, BTreeMap<String, f64>>,
    /// By section (where the numbers mean something: a platform for memory,
    /// a machine for timings), then by group, then by metric.
    #[serde(flatten)]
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
    /// A memory metric past its tolerance: a failure.
    Over(Budget),
    /// A timing past its baseline's tolerance, below its ceiling: reported,
    /// never a failure.
    Drifted(Budget),
    /// A timing past its ceiling: slower than tolerable, a failure.
    OverCeiling(f64),
    /// Within, and so far below that the budget can come down to the measure.
    Lowerable(Budget),
    /// No budget recorded for it in this section yet.
    Unbudgeted,
    /// Budgeted, and not measured: the GPU side of a run whose timestamps
    /// were lost, say. Never a silent pass.
    Unmeasured(Budget),
}

/// A timing's tolerance from the noise the measures showed: three times
/// their deviations combined in quadrature, relative to `total`, never under
/// `TIMING_DRIFT`.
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
    tolerance.max(TIMING_DRIFT)
}

impl Budgets {
    /// Each metric of `group` measured against its ceiling and this
    /// section's budget, and each budgeted one not measured.
    pub fn verdicts(
        &self,
        kind: BudgetKind,
        section: &str,
        group: &str,
        measured: &BTreeMap<String, f64>,
    ) -> Vec<MetricVerdict> {
        let budgets = self
            .sections
            .get(section)
            .and_then(|groups| groups.get(group));
        let ceilings = self.ceilings.get(group);
        measured
            .iter()
            .map(|(metric, &measured)| {
                let passed_ceiling = (ceilings.and_then(|metrics| metrics.get(metric)))
                    .copied()
                    .filter(|ceiling| measured > *ceiling);
                let budget = budgets.and_then(|metrics| metrics.get(metric)).copied();
                let verdict = match (passed_ceiling, budget) {
                    (Some(ceiling), _) => Verdict::OverCeiling(ceiling),
                    (None, None) => Verdict::Unbudgeted,
                    (None, Some(budget)) if measured > budget.value * (1.0 + budget.tolerance) => {
                        match kind {
                            BudgetKind::Memory => Verdict::Over(budget),
                            BudgetKind::Timings => Verdict::Drifted(budget),
                        }
                    }
                    (None, Some(budget)) if measured < budget.value * (1.0 - RATCHET) => {
                        Verdict::Lowerable(budget)
                    }
                    (None, Some(_)) => Verdict::Within,
                };
                MetricVerdict {
                    group: group.to_owned(),
                    metric: metric.clone(),
                    measured,
                    verdict,
                }
            })
            .chain(
                budgets
                    .into_iter()
                    .flatten()
                    .filter(|(metric, _)| !measured.contains_key(*metric))
                    .map(|(metric, &budget)| MetricVerdict {
                        group: group.to_owned(),
                        metric: metric.clone(),
                        measured: 0.0,
                        verdict: Verdict::Unmeasured(budget),
                    }),
            )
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
        for (group, metrics) in &self.ceilings {
            if !text.is_empty() {
                text.push('\n');
            }
            text += &format!("[ceilings.{}]\n", quoted(group));
            for (metric, ceiling) in metrics {
                text += &format!("{} = {}\n", quoted(metric), toml::Value::Float(*ceiling));
            }
        }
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

    /// Replaces `group`'s budgets in `section` with `measured`: a metric no
    /// longer measured goes with them. Unless `raises` records them, a
    /// metric measured above its budget keeps it; those are returned, each
    /// with its measure.
    pub fn record_group(
        &mut self,
        section: &str,
        group: &str,
        mut measured: BTreeMap<String, Budget>,
        raises: Raises,
    ) -> Vec<(String, Budget, f64)> {
        let mut kept = Vec::new();
        let previous = self
            .sections
            .get(section)
            .and_then(|groups| groups.get(group));
        if let (Raises::Kept, Some(previous)) = (raises, previous) {
            for (metric, budget) in &mut measured {
                if let Some(&before) = previous.get(metric)
                    && budget.value > before.value
                {
                    kept.push((metric.clone(), before, budget.value));
                    *budget = before;
                }
            }
        }
        self.set_group(section, group, measured);
        kept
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

/// What recording budgets does with a metric measured above its budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Raises {
    /// Keeps the budget: a raise is a decision, made with `--allow-raise`.
    Kept,
    Recorded,
}

/// How far above its budget a heap or an allocation count may land,
/// relative: background threads allocate a little, whenever.
pub const MEMORY_TOLERANCE: f64 = 0.10;

/// What a bench's flags ask of its budgets.
#[derive(clap::Args, Debug, Clone)]
pub struct BudgetArgs {
    /// Measure memory only - its minimum of samples, no warm-up - and verify
    /// it against its budgets: what CI runs, in debug
    #[arg(long)]
    pub memory_only: bool,

    /// Verify the timings against their budgets for this machine
    #[arg(long, conflicts_with = "memory_only")]
    pub verify_budgets: bool,

    /// Record what ran as its budgets in `budgets.toml`, for this platform
    /// (memory) or this machine (timings): those it lowers and those it adds,
    /// keeping the ones measured higher unless `--allow-raise`
    #[arg(long, conflicts_with = "verify_budgets")]
    pub update_budgets: bool,

    /// With `--update-budgets`: also record the budgets measured above what
    /// they were, which it otherwise keeps. Say why in the commit message
    #[arg(long, requires = "update_budgets")]
    pub allow_raise: bool,

    /// With `--update-budgets`: record them from `DIR/<bench>.json`, an earlier
    /// `--out DIR` run, instead of measuring again - for the machine and the
    /// build profile that run had. Relative to `src/`
    #[arg(
        long,
        value_name = "DIR",
        requires = "update_budgets",
        conflicts_with_all = ["out", "compare"]
    )]
    pub from: Option<PathBuf>,
}

/// What a run does with the budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetAction {
    None,
    Verify,
    Record,
}

/// Which numbers a run budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetKind {
    Memory,
    Timings,
}

impl BudgetArgs {
    /// The report of the bench named `bench` that `--from` names, resolved
    /// from the workspace root.
    pub fn saved_run_of(&self, bench: &str) -> Result<Option<PathBuf>> {
        self.from
            .as_deref()
            .map(|folder| Ok(from_workspace_root(folder)?.join(format!("{bench}.json"))))
            .transpose()
    }

    pub fn raises(&self) -> Raises {
        if self.allow_raise {
            Raises::Recorded
        } else {
            Raises::Kept
        }
    }

    pub fn action(&self) -> BudgetAction {
        if self.update_budgets {
            BudgetAction::Record
        } else if self.memory_only || self.verify_budgets {
            BudgetAction::Verify
        } else {
            BudgetAction::None
        }
    }

    pub fn kind(&self) -> BudgetKind {
        if self.memory_only {
            BudgetKind::Memory
        } else {
            BudgetKind::Timings
        }
    }
}

impl BudgetKind {
    /// Where its numbers mean something. Memory depends on the OS, on the GPU
    /// backend (wgpu's own allocations differ) and on the build profile
    /// (debug allocates where optimized code doesn't); timings on the
    /// machine.
    pub fn section(self, machine: &MachineInfo, build_profile: BuildProfile) -> String {
        match self {
            Self::Memory => format!(
                "memory {} {} {build_profile}",
                std::env::consts::OS,
                machine.gpu_backend
            ),
            Self::Timings => format!("timings {} | {build_profile}", machine.identity()),
        }
    }
}

/// Warns that timings measured now will be noisy, or refuses to verify or
/// record timing budgets with them.
#[expect(clippy::print_stdout, reason = "a bench's report, to its terminal")]
pub fn verify_timings_reliable(power: PowerState, action: BudgetAction) -> Result<()> {
    if let Some(reason) = power.throttling_reason() {
        if action != BudgetAction::None {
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

/// Each group's budgets, as measured: metric by metric, the measure and the
/// tolerance its noise asks for.
pub type GroupBudgets = BTreeMap<String, BTreeMap<String, Budget>>;

/// Records `measured` as the budgets of its groups in `section` of `file`.
#[expect(clippy::print_stdout, reason = "a bench's report, to its terminal")]
pub fn record_budgets(
    file: &Path,
    section: &str,
    measured: &GroupBudgets,
    raises: Raises,
) -> Result<()> {
    let mut budgets = Budgets::read(file)?;
    for (group, metrics) in measured {
        for (metric, budget, measure) in
            budgets.record_group(section, group, metrics.clone(), raises)
        {
            println!(
                "  {group}  {metric}: {measure:.4} above its budget {:.4}, kept: `--allow-raise` records it",
                budget.value
            );
        }
    }
    budgets.write(file)?;
    println!(
        "Budgets of {} groups recorded in {}, section '{section}'.",
        measured.len(),
        file.display()
    );
    Ok(())
}

/// Verifies `measured` against the budgets of `section` in `file`. The
/// groups over budget are measured again by `measure_again`, which answers
/// what it measured and the groups it could not: only a regression that
/// persists fails. Prints the budgets to record for the groups that have
/// none.
#[expect(clippy::print_stdout, reason = "a bench's report, to its terminal")]
pub fn verify_budgets(
    file: &Path,
    kind: BudgetKind,
    section: &str,
    measured: &GroupBudgets,
    measure_again: impl FnOnce(&BTreeSet<String>) -> Result<(GroupBudgets, BTreeSet<String>)>,
) -> Result<()> {
    let budgets = Budgets::read(file)?;
    let verdicts_of = |group: &str, metrics: &BTreeMap<String, Budget>| {
        let values = metrics
            .iter()
            .map(|(metric, budget)| (metric.clone(), budget.value))
            .collect();
        budgets.verdicts(kind, section, group, &values)
    };
    let mut verdicts: Vec<MetricVerdict> = measured
        .iter()
        .flat_map(|(group, metrics)| verdicts_of(group, metrics))
        .collect();
    let groups_with = |verdicts: &[MetricVerdict], is_wanted: fn(&Verdict) -> bool| {
        verdicts
            .iter()
            .filter(|verdict| is_wanted(&verdict.verdict))
            .map(|verdict| verdict.group.clone())
            .collect::<BTreeSet<String>>()
    };
    let over = groups_with(&verdicts, |verdict| {
        matches!(verdict, Verdict::Over(_) | Verdict::OverCeiling(_))
    });
    let mut measured_once = BTreeSet::new();
    if !over.is_empty() {
        println!("Measuring the {} groups over budget again...", over.len());
        let (second, failed) = measure_again(&over)?;
        for group in &over {
            match second.get(group) {
                Some(metrics) if !failed.contains(group) => {
                    verdicts.retain(|verdict| &verdict.group != group);
                    verdicts.extend(verdicts_of(group, metrics));
                }
                _ => {
                    measured_once.insert(group.clone());
                }
            }
        }
    }
    let unbudgeted = groups_with(&verdicts, |verdict| *verdict == Verdict::Unbudgeted);
    let proposed = (!unbudgeted.is_empty()).then(|| {
        let mut proposed = Budgets::default();
        for group in &unbudgeted {
            if let Some(metrics) = measured.get(group) {
                proposed.set_group(section, group, metrics.clone());
            }
        }
        proposed
    });
    report_verdicts(&verdicts, section, proposed.as_ref(), &measured_once, file)
}

/// Prints each budget over, drifted or lowerable, and the budgets proposed
/// for the groups that have none; fails when one is over its tolerance (a
/// memory metric) or its ceiling (a timing). `measured_once` are the groups
/// whose second measure failed.
#[expect(clippy::print_stdout, reason = "a bench's report, to its terminal")]
fn report_verdicts(
    verdicts: &[MetricVerdict],
    section: &str,
    proposed_budgets: Option<&Budgets>,
    measured_once: &BTreeSet<String>,
    budgets_file: &Path,
) -> Result<()> {
    let mut over = 0;
    let mut over_ceiling = 0;
    let mut unmeasured = 0;
    for verdict in verdicts {
        let MetricVerdict {
            group,
            metric,
            measured,
            verdict,
        } = verdict;
        let once = if measured_once.contains(group) {
            " (measured once: its second measure failed)"
        } else {
            ""
        };
        match verdict {
            Verdict::OverCeiling(ceiling) => {
                over_ceiling += 1;
                println!(
                    "  {}  {group}  {metric}: {measured:.2}, past {ceiling:.2}, the most we call tolerable{once}",
                    "OVER ITS CEILING".red()
                );
            }
            Verdict::Drifted(budget) => println!(
                "  {}  {group}  {metric}: {measured:.2}, {:.1}x its baseline {:.2}: worth a look when convenient",
                "DRIFTED".yellow(),
                measured / budget.value,
                budget.value
            ),
            Verdict::Over(budget) => {
                over += 1;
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
            Verdict::Unmeasured(_) => {
                unmeasured += 1;
                println!("  {}  {group}  {metric}", "BUDGETED, NOT MEASURED".red());
            }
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
    if over_ceiling > 0 {
        return Err(
            user_error!("{over_ceiling} timings slower than tolerable").fix(
                "profile what grew (`/profile`), or raise the ceiling in the budgets file if the limit itself was wrong, saying why in the commit message",
            ),
        );
    }
    if over > 0 {
        return Err(user_error!("{over} budgets exceeded").fix(
            "if the growth is deliberate, record it with `--update-budgets` and say why in the commit message; if CI's GPU driver changed, record the new numbers it printed",
        ));
    }
    if unmeasured > 0 {
        return Err(user_error!("{unmeasured} budgets were not measured").fix(
            "a GPU budget needs every test of its group timed on the GPU: check the device still has timestamps, or remove the budget",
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
                BudgetKind::Memory,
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
        // A budgeted metric this run did not measure is reported, not passed.
        let only_exact = budgets.verdicts(
            BudgetKind::Memory,
            "windows",
            "graph/atomic",
            &BTreeMap::from([("exact".to_owned(), 100.0)]),
        );
        assert!(only_exact.iter().any(|verdict| verdict.metric == "noisy"
            && matches!(verdict.verdict, Verdict::Unmeasured(_))));
        assert_eq!(
            Budgets::from_toml(&budgets.to_toml()).unwrap().sections,
            budgets.sections
        );
        assert_eq!(
            budgets.verdicts(
                BudgetKind::Memory,
                "linux",
                "graph/atomic",
                &BTreeMap::from([("exact".to_owned(), 1.0)])
            )[0]
            .verdict,
            Verdict::Unbudgeted
        );
    }

    /// A timing past its baseline's tolerance only drifts; past its
    /// ceiling, which holds on every machine and with no baseline, it fails.
    #[test]
    fn a_timing_drifts_past_its_baseline_and_fails_past_its_ceiling() {
        let mut budgets = Budgets::from_toml(
            r#"
            [ceilings.group]
            frame = 8.0
            "#,
        )
        .unwrap();
        budgets.set_group(
            "machine",
            "group",
            BTreeMap::from([(
                "frame".to_owned(),
                Budget {
                    value: 1.0,
                    tolerance: TIMING_DRIFT,
                },
            )]),
        );
        let verdict = |section: &str, measured: f64| {
            budgets.verdicts(
                BudgetKind::Timings,
                section,
                "group",
                &BTreeMap::from([("frame".to_owned(), measured)]),
            )[0]
            .verdict
        };
        assert_eq!(verdict("machine", 1.4), Verdict::Within);
        assert!(matches!(verdict("machine", 2.0), Verdict::Drifted(_)));
        assert_eq!(verdict("machine", 9.0), Verdict::OverCeiling(8.0));
        assert_eq!(verdict("another machine", 9.0), Verdict::OverCeiling(8.0));
        let reread = Budgets::from_toml(&budgets.to_toml()).unwrap();
        assert_eq!(reread.ceilings, budgets.ceilings);
        assert_eq!(reread.sections, budgets.sections);
    }

    /// Recording lowers a budget, adds a new one and drops one no longer
    /// measured, but keeps a budget measured higher unless raises are
    /// allowed.
    #[test]
    fn recording_keeps_a_raise_unless_allowed() {
        let budget = |value: f64| Budget {
            value,
            tolerance: 0.1,
        };
        let mut budgets = Budgets::default();
        budgets.set_group(
            "windows",
            "group",
            BTreeMap::from([
                ("faster".to_owned(), budget(10.0)),
                ("slower".to_owned(), budget(10.0)),
                ("gone".to_owned(), budget(10.0)),
            ]),
        );
        let measured = BTreeMap::from([
            ("faster".to_owned(), budget(8.0)),
            ("slower".to_owned(), budget(12.0)),
            ("new".to_owned(), budget(5.0)),
        ]);

        let kept = budgets.record_group("windows", "group", measured.clone(), Raises::Kept);
        assert_eq!(kept, vec![("slower".to_owned(), budget(10.0), 12.0)]);
        assert_eq!(
            budgets.sections["windows"]["group"],
            BTreeMap::from([
                ("faster".to_owned(), budget(8.0)),
                ("slower".to_owned(), budget(10.0)),
                ("new".to_owned(), budget(5.0)),
            ])
        );

        let kept = budgets.record_group("windows", "group", measured.clone(), Raises::Recorded);
        assert!(kept.is_empty());
        assert_eq!(budgets.sections["windows"]["group"], measured);
    }
}
