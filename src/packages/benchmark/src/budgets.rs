//! A stored baseline per metric, with a tolerance, so growth over versions is
//! a deliberate act - `--update-budgets`, with its reason in the commit
//! message - never drift nobody noticed.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utils::{Result, ResultExt};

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
