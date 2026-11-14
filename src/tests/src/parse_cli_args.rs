use crate::{PreviewSize, Result, RunMode, all_tests_to_run::Filters, test_kind::Kind};
use clap::{ArgGroup, Parser};
use std::path::{Path, PathBuf};
use utils::ImageSize;
use utils::user_error;

pub struct Args {
    pub filters: Filters,
    pub run_mode: RunMode,
    pub refs_override: Option<PathBuf>,
    pub verbose: bool,
    pub isolated: bool,
    pub scope_timings_out: Option<PathBuf>,
    pub trace_out: Option<PathBuf>,
    pub graph_dump: Option<usize>,
    pub graph_ignore: Vec<String>,
}

/// Which tests to run, shared by the snapshot suite and the benchmark.
#[derive(clap::Args)]
pub struct FilterArgs {
    /// Run only tests of a given kind: 'isf', 'graph', etc. (repeatable)
    #[arg(long, value_parser = parse_kind)]
    pub kind: Vec<Kind>,

    /// Run tests in a specific group (repeatable, supports * wildcards)
    #[arg(long, value_name = "PATTERN")]
    pub group: Vec<String>,

    /// Run a specific test by name (repeatable, supports * wildcards)
    #[arg(long, value_name = "PATTERN")]
    pub test: Vec<String>,

    /// Exclude a kind from the run (repeatable)
    #[arg(long, value_name = "KIND", value_parser = parse_kind)]
    pub ignore_kind: Vec<Kind>,

    /// Exclude a group from the run (repeatable, supports * wildcards)
    #[arg(long, value_name = "PATTERN")]
    pub ignore_group: Vec<String>,

    /// Exclude a test by name (repeatable, supports * wildcards).
    #[arg(long, value_name = "PATTERN")]
    pub ignore_test: Vec<String>,
}

impl FilterArgs {
    pub fn into_filters(self) -> Filters {
        Filters {
            kinds: self.kind,
            groups: self.group,
            tests: self.test,
            ignore_kinds: self.ignore_kind,
            ignore_groups: self.ignore_group,
            ignore_tests: self.ignore_test,
        }
    }
}

/// Snapshot-test runner. Run every test, or filter down to a kind/group/test.
#[derive(Parser)]
#[command(
    // --update-refs / --create-refs / --preview each pick a run mode; at most one.
    group(ArgGroup::new("run_mode").args(["update_refs", "create_refs", "preview"]).multiple(false))
)]
struct Cli {
    #[command(flatten)]
    filters: FilterArgs,

    /// Dump the graph with the specified nesting depth
    #[arg(long, value_name = "DEPTH", default_missing_value = "0", num_args = 0..=1)]
    graph: Option<usize>,

    /// Ignore nodes by name when dumping the graph
    #[arg(long, value_name = "IGNORE_LIST", default_value = "Constant, Variable, RenderSize, OrbitCamera", value_delimiter = ',', num_args = 0..)]
    graph_ignore: Vec<String>,

    /// Overwrite all reference images with current output
    #[arg(long)]
    update_refs: bool,

    /// Generate references only for tests that don't have one yet
    #[arg(long)]
    create_refs: bool,

    /// Preview: render every test into tmp/, no compare, no refs update. Optionally sized as `1920x1080` or `*2`
    #[arg(long, value_name = "WxH|*N", num_args = 0..=1, default_missing_value = "", value_parser = parse_preview)]
    preview: Option<PreviewSize>,

    /// Compare against the references in DIR instead of refs/, rendering each
    /// frame at that reference's own size. For measuring how close we are to a
    /// foreign reference set (e.g. `refs-gltf`); we never write new refs to that folder.
    #[arg(long, value_name = "DIR", conflicts_with = "run_mode")]
    refs_override: Option<PathBuf>,

    /// Time every scope while the tests run (each executed op, task slice,
    /// compile phase), and write their statistics per scope and thread to
    /// FILE, as JSON (`guidelines/profiling.md`)
    #[arg(long, value_name = "FILE")]
    scope_timings_out: Option<PathBuf>,

    /// Write a trace of every scope to FILE, in the Chrome trace format that
    /// ui.perfetto.dev opens
    #[arg(long, value_name = "FILE")]
    trace_out: Option<PathBuf>,

    /// Print each test name as it runs
    #[arg(long, short)]
    verbose: bool,

    /// Give each test an empty cache store instead of the one every test
    /// shares: to bisect a failure that depends on which tests ran before
    #[arg(long)]
    isolated: bool,
}

pub fn parse_cli_args() -> Result<Args> {
    // `parse()` prints help / usage and exits with the right code on `--help` or a
    // malformed argument, so only well-formed invocations get past this line.
    let cli = Cli::parse();

    let run_mode = if cli.update_refs {
        RunMode::UpdateRefs
    } else if cli.create_refs {
        RunMode::CreateMissingRefs
    } else if let Some(preview_size) = cli.preview {
        RunMode::Preview(preview_size)
    } else {
        RunMode::Compare
    };

    // Resolved against the crate root, like `refs/` and `tmp/` are. Checked here
    // rather than at first use so a typo fails before rendering anything.
    let refs_override = cli
        .refs_override
        .map(|dir| Path::new(env!("CARGO_MANIFEST_DIR")).join(dir));
    if let Some(dir) = &refs_override
        && !dir.is_dir()
    {
        return Err(user_error!(
            "--refs-override '{}' is not a directory. Pass a reference folder next to `refs/`, \
         e.g. `--refs-override refs-gltf`.",
            dir.display()
        ));
    }

    let args = Args {
        filters: cli.filters.into_filters(),
        run_mode,
        refs_override,
        verbose: cli.verbose,
        isolated: cli.isolated,
        scope_timings_out: cli.scope_timings_out,
        trace_out: cli.trace_out,
        graph_dump: cli.graph,
        graph_ignore: cli
            .graph_ignore
            .into_iter()
            .map(|s| s.trim().to_string())
            .collect(),
    };

    Ok(args)
}

fn parse_kind(value: &str) -> std::result::Result<Kind, String> {
    Kind::from_arg(value).map_err(|e| e.to_string())
}

/// `--preview`'s optional value: empty (the flag alone) means unspecified size,
/// otherwise `1920x1080` (resolution) or `*2` (scale).
fn parse_preview(value: &str) -> std::result::Result<PreviewSize, String> {
    if value.is_empty() {
        Ok(PreviewSize::Unspecified)
    } else if let Some(resolution) = parse_resolution(value) {
        Ok(PreviewSize::Resolution(resolution))
    } else if let Some(scale) = parse_scale(value) {
        Ok(PreviewSize::Scale(scale))
    } else {
        Err("expected no value, or a size like `1920x1080` or `*2`".to_string())
    }
}

fn parse_resolution(value: &str) -> Option<ImageSize> {
    let (width, height) = value.split_once('x')?;
    let width: u32 = width.parse().ok()?;
    let height: u32 = height.parse().ok()?;
    ImageSize::new(width, height).ok()
}

fn parse_scale(value: &str) -> Option<f32> {
    let (nothing, scale) = value.split_once('*')?;
    if !nothing.is_empty() {
        return None;
    }
    let scale: f32 = scale.parse().ok()?;
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }

    Some(scale)
}
