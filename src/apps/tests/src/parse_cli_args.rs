use crate::{
    all_tests_to_run::Filters, compare_images::ComparisonTolerance, test_kind::Kind, PreviewSize,
    Result, RunMode,
};
use clap::{ArgGroup, Parser};
use std::path::PathBuf;
use utils::ImageSize;

pub struct Args {
    pub filters: Filters,
    pub reference_dir: Option<PathBuf>,
    pub reference_override_dir: Option<PathBuf>,
    pub run_mode: RunMode,
    pub verbose: bool,
    pub benchmark: bool,
    pub tolerance: ComparisonTolerance,
}

/// Snapshot-test runner. Run every test, or filter down to a kind/folder/file.
#[derive(Parser)]
#[command(
    // --update-refs / --create-refs / --preview each pick a run mode; at most one.
    group(ArgGroup::new("run_mode").args(["update_refs", "create_refs", "preview"]).multiple(false))
)]
struct Cli {
    /// Run only tests of a given kind: 'isf', 'irgraph', etc. (repeatable)
    #[arg(long, value_parser = parse_kind)]
    kind: Vec<Kind>,

    /// Run tests in a specific folder (repeatable, supports * wildcards)
    #[arg(long, value_name = "PATTERN")]
    folder: Vec<String>,

    /// Run a specific test by name, without extension (repeatable, supports * wildcards)
    #[arg(long, value_name = "PATTERN")]
    file: Vec<String>,

    /// Exclude a kind from the run (repeatable)
    #[arg(long, value_name = "KIND", value_parser = parse_kind)]
    ignore_kind: Vec<Kind>,

    /// Exclude a folder from the run (repeatable, supports * wildcards)
    #[arg(long, value_name = "PATTERN")]
    ignore_folder: Vec<String>,

    /// Exclude a test by name (repeatable, supports * wildcards).
    #[arg(long, value_name = "PATTERN")]
    ignore_file: Vec<String>,

    /// Reference image folder (default: apps/tests/refs/)
    #[arg(long, value_name = "DIR")]
    refs: Option<PathBuf>,

    /// Optional folder of override references: any per-test reference here takes precedence; tests without an override fall back to --refs. Used by CI to document shaders that drift between dev GPUs and lavapipe
    #[arg(long, value_name = "DIR")]
    refs_override: Option<PathBuf>,

    /// Overwrite all reference images with current output
    #[arg(long)]
    update_refs: bool,

    /// Generate references only for tests that don't have one yet
    #[arg(long)]
    create_refs: bool,

    /// Preview: render every test into tmp/, no compare, no refs update. Optionally sized as `1920x1080` or `*2`
    #[arg(long, value_name = "WxH|*N", num_args = 0..=1, default_missing_value = "", value_parser = parse_preview)]
    preview: Option<PreviewSize>,

    /// Measure render time for each test
    #[arg(long)]
    benchmark: bool,

    /// Print each test name as it runs
    #[arg(long, short)]
    verbose: bool,

    /// Minimum SSIM score to accept as a success, in [0, 1]
    #[arg(long, value_name = "F", value_parser = parse_ssim)]
    ssim: Option<f64>,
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

    let mut tolerance = ComparisonTolerance::STRICT;
    if let Some(min_ssim) = cli.ssim {
        tolerance.min_ssim = min_ssim;
    }

    let args = Args {
        filters: Filters {
            kinds: cli.kind,
            folders: cli.folder,
            files: cli.file,
            ignore_kinds: cli.ignore_kind,
            ignore_folders: cli.ignore_folder,
            ignore_files: cli.ignore_file,
        },
        reference_dir: cli.refs,
        reference_override_dir: cli.refs_override,
        run_mode,
        verbose: cli.verbose,
        benchmark: cli.benchmark,
        tolerance,
    };

    verify_args(&args)?;

    Ok(args)
}

fn parse_kind(value: &str) -> std::result::Result<Kind, String> {
    Kind::from_arg(value).map_err(|e| e.to_string())
}

fn parse_ssim(value: &str) -> std::result::Result<f64, String> {
    let parsed: f64 = value
        .parse()
        .map_err(|e| format!("invalid float ({value:?}): {e}"))?;
    if !(0.0..=1.0).contains(&parsed) {
        return Err(format!("must be in [0, 1], got {parsed}"));
    }
    Ok(parsed)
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

fn verify_args(args: &Args) -> Result<()> {
    // --refs-override only makes sense in Compare mode. In write modes the override
    // folder is curated by hand (see refs-ci/README.md) and auto-writing to it
    // would silently break that convention. Fail loudly instead of silently
    // ignoring the flag. See `77-CI Tests and Release Builds.md`.
    if args.reference_override_dir.is_some() && args.run_mode != RunMode::Compare {
        return Err(
            "--refs-override cannot be combined with --update-refs or --create-refs. \
             The override folder is curated manually; drop --refs-override to refresh \
             the primary refs instead."
                .into(),
        );
    }
    Ok(())
}

fn parse_resolution(value: &str) -> Option<ImageSize> {
    let (width, height) = value.split_once('x')?;
    let width: u32 = width.parse().ok()?;
    let height: u32 = height.parse().ok()?;
    Some(ImageSize { width, height })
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
