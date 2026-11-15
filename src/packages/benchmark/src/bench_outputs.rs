use crate::ScopeOutputs;
use std::path::{Path, PathBuf};
use utils::{OptionExt, Result, ResultExt};

/// Where a bench writes and reads its reports: one folder for every bench,
/// each writing its own files in it, so `cargo bench --workspace` gives the
/// same flags to both without one overwriting the other.
#[derive(clap::Args)]
pub struct BenchOutputs {
    /// Write every sample to DIR/<bench>.json, for a later `--compare`.
    /// Relative to the workspace root, `src/`
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,

    /// Compare against DIR/<bench>.json, from an earlier `--out DIR`: prints
    /// what changed significantly. Only from the same machine and build
    /// profile. Relative to `src/`
    #[arg(long, value_name = "DIR")]
    compare: Option<PathBuf>,

    /// Also time every scope while measuring (each executed op, task slice,
    /// compile phase), into DIR/<bench>-scope-timings.json in the `--out`
    /// folder (`guidelines/profiling.md`). The recorder's cost is then in the
    /// timings
    #[arg(long, requires = "out")]
    scope_timings: bool,

    /// Also write a trace of every scope, into DIR/<bench>-trace.json in the
    /// `--out` folder, in the Chrome trace format that ui.perfetto.dev opens.
    /// The recorder's cost is then in the timings
    #[arg(long, requires = "out")]
    trace: bool,
}

/// The files of one bench, resolved from [`BenchOutputs`].
pub struct BenchFiles {
    pub report: Option<PathBuf>,
    pub baseline: Option<PathBuf>,
    pub scopes: ScopeOutputs,
}

impl BenchOutputs {
    /// The files of the bench named `bench`, their folders resolved from the
    /// workspace root.
    pub fn files_of(&self, bench: &str) -> Result<BenchFiles> {
        let out = self.out.as_deref().map(from_workspace_root).transpose()?;
        let in_out = |wanted: bool, suffix: &str| {
            out.as_ref()
                .filter(|_| wanted)
                .map(|folder| folder.join(format!("{bench}{suffix}.json")))
        };
        let baseline = match &self.compare {
            Some(folder) => Some(from_workspace_root(folder)?.join(format!("{bench}.json"))),
            None => None,
        };
        Ok(BenchFiles {
            report: in_out(true, ""),
            baseline,
            scopes: ScopeOutputs {
                scope_timings_out: in_out(self.scope_timings, "-scope-timings"),
                trace_out: in_out(self.trace, "-trace"),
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
    std::path::absolute(workspace_root.join(path)).context("the path can't be made absolute")
}
