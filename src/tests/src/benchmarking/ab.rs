//! `--ab`: this binary and another, test by test.

use super::{BENCH_NAME, print_changes};
use crate::Result;
use crate::all_tests_to_run::{Filters, all_tests, tests_to_run};
use benchmark::BenchmarkReport;
use benchmark::read_report;
use colored::Colorize;
use std::path::Path;
use std::time::Duration;
use utils::{ResultExt, user_error};

/// Measures each test that `filters` keeps in this binary and in `other`,
/// one process per test and side, alternating which side goes first, and
/// prints what `other` changed.
pub(super) fn run_ab(other: &Path, filters: &Filters, phase_time_limit: Duration) -> Result<()> {
    let this = std::env::current_exe().context("finding this benchmark's own binary")?;
    let folder = tempfile::tempdir().context("making a folder for the A/B runs")?;
    let (mut this_report, mut other_report): (Option<BenchmarkReport>, Option<BenchmarkReport>) =
        (None, None);
    for (index, test) in tests_to_run(all_tests()?, filters)?.into_iter().enumerate() {
        let mut sides = [
            (this.as_path(), &mut this_report, "this"),
            (other, &mut other_report, "other"),
        ];
        if index % 2 == 1 {
            sides.reverse();
        }
        for (exe, merged, side) in sides {
            let out = folder.path().join(side);
            let status = utils::command(exe)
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
            let report: BenchmarkReport = read_report(&out.join(format!("{BENCH_NAME}.json")))?;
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
