use crate::{ScopeOutputs, read_report};
use std::path::{Path, PathBuf};
use utils::{OptionExt, Result, ResultExt};

/// Where a bench writes and reads its reports: one folder for every bench,
/// each writing its own files in it, so `cargo bench --workspace` gives the
/// same flags to both without one overwriting the other.
#[derive(clap::Args)]
pub struct BenchOutputs {
    /// Write every sample to `DIR/<bench>.json`, for a later `--compare`.
    /// Relative to the workspace root, `src/`
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,

    /// Compare against `DIR/<bench>.json`, from an earlier `--out DIR`: prints
    /// what changed significantly. Only from the same machine and build
    /// profile. Relative to `src/`
    #[arg(long, value_name = "DIR")]
    compare: Option<PathBuf>,

    /// Also time every scope while measuring (each executed op, task slice,
    /// compile phase), into `DIR/<bench>-scope-timings.json` in the `--out`
    /// folder (`guidelines/profiling.md`). The recorder's cost is then in the
    /// timings
    #[arg(long, requires = "out")]
    scope_timings: bool,

    /// Also write a trace of every scope, into `DIR/<bench>-trace.json` in the
    /// `--out` folder, in the Chrome trace format that ui.perfetto.dev opens.
    /// The recorder's cost is then in the timings
    #[arg(long, requires = "out")]
    trace: bool,
}

/// The files of one bench, resolved from [`BenchOutputs`].
pub struct BenchFiles {
    pub report_path: Option<PathBuf>,
    pub baseline_path: Option<PathBuf>,
    pub scopes: ScopeOutputs,
}

impl BenchFiles {
    /// The `--compare` report, read before measuring so a wrong path fails
    /// at once rather than minutes later.
    pub fn read_baseline<Report: serde::de::DeserializeOwned>(&self) -> Result<Option<Report>> {
        self.baseline_path.as_deref().map(read_report).transpose()
    }
}

impl BenchOutputs {
    /// The files of the bench named `bench`, their folders resolved from the
    /// workspace root.
    pub fn files_of(&self, bench: &str) -> Result<BenchFiles> {
        let out = self.out.as_deref().map(from_workspace_root).transpose()?;
        let out_file = |suffix: &str| {
            out.as_ref()
                .map(|folder| folder.join(format!("{bench}{suffix}.json")))
        };
        let baseline_path = match &self.compare {
            Some(folder) => Some(from_workspace_root(folder)?.join(format!("{bench}.json"))),
            None => None,
        };
        Ok(BenchFiles {
            report_path: out_file(""),
            baseline_path,
            scopes: ScopeOutputs {
                scope_timings_out: out_file("-scope-timings").filter(|_| self.scope_timings),
                trace_out: out_file("-trace").filter(|_| self.trace),
            },
        })
    }
}

/// `path` resolved from the workspace root, `src/`: cargo runs each bench
/// from its own package's folder, so a path relative to that would mean
/// something different for each bench.
pub fn from_workspace_root(path: &Path) -> Result<PathBuf> {
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .internal_context("the benchmark crate is two folders under the workspace root")?;
    // `absolute` also folds a `..` away on Windows, for the paths it prints.
    std::path::absolute(workspace_root.join(path))
        .with_context(|| format!("making {} absolute", path.display()))
}
