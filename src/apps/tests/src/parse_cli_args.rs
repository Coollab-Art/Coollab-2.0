use crate::{
    PreviewSize, RunMode, all_tests_to_run::Filters, compare_images::ComparisonTolerance,
    test_definition::Kind,
};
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

pub fn parse_cli_args() -> Args {
    let mut args = Args {
        filters: Filters::default(),
        reference_dir: None,
        reference_override_dir: None,
        run_mode: RunMode::Compare,
        verbose: false,
        benchmark: false,
        tolerance: ComparisonTolerance::STRICT,
    };

    let mut run_mode: Option<(RunMode, &'static str)> = None; // The run mode is set by at most one of --update-refs / --create-refs / --scale / --resolution. Track which flag set it so a second one errors naming both.

    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--kind" => {
                let value = iter.next().unwrap_or_else(|| {
                    eprintln!("--kind requires a value ({})", Kind::accepted_args());
                    std::process::exit(1);
                });
                let kind = Kind::from_arg(&value).unwrap_or_else(|e| {
                    eprintln!("--kind: {e}");
                    std::process::exit(1);
                });
                args.filters.kinds.push(kind);
            }
            "--ignore-kind" => {
                let value = iter.next().unwrap_or_else(|| {
                    eprintln!("--ignore-kind requires a value ({})", Kind::accepted_args());
                    std::process::exit(1);
                });
                let kind = Kind::from_arg(&value).unwrap_or_else(|e| {
                    eprintln!("--ignore-kind: {e}");
                    std::process::exit(1);
                });
                args.filters.ignore_kinds.push(kind);
            }
            "--folder" => {
                let value = iter.next().unwrap_or_else(|| {
                    eprintln!("--folder requires a value");
                    std::process::exit(1);
                });
                args.filters.folders.push(value);
            }
            "--ignore-folder" => {
                let value = iter.next().unwrap_or_else(|| {
                    eprintln!("--ignore-folder requires a value");
                    std::process::exit(1);
                });
                args.filters.ignore_folders.push(value);
            }
            "--file" => {
                let value = iter.next().unwrap_or_else(|| {
                    eprintln!("--file requires a value");
                    std::process::exit(1);
                });
                args.filters.files.push(value);
            }
            "--ignore-file" => {
                let value = iter.next().unwrap_or_else(|| {
                    eprintln!("--ignore-file requires a value");
                    std::process::exit(1);
                });
                args.filters.ignore_files.push(value);
            }
            "--refs" => {
                if let Some(value) = iter.next() {
                    args.reference_dir = Some(PathBuf::from(value));
                } else {
                    eprintln!("--refs requires a value");
                    std::process::exit(1);
                }
            }
            "--refs-override" => {
                if let Some(value) = iter.next() {
                    args.reference_override_dir = Some(PathBuf::from(value));
                } else {
                    eprintln!("--refs-override requires a value");
                    std::process::exit(1);
                }
            }
            "--min-ssim" => {
                let value = iter.next().unwrap_or_else(|| {
                    eprintln!("--min-ssim requires a value in [0, 1]");
                    std::process::exit(1);
                });
                let parsed: f64 = value.parse().unwrap_or_else(|e| {
                    eprintln!("--min-ssim: invalid float ({value:?}): {e}");
                    std::process::exit(1);
                });
                if !(0.0..=1.0).contains(&parsed) {
                    eprintln!("--min-ssim must be in [0, 1], got {parsed}");
                    std::process::exit(1);
                }
                args.tolerance.min_ssim = parsed;
            }
            "--update-refs" => set_run_mode(&mut run_mode, RunMode::UpdateAll, "--update-refs"),
            "--create-refs" => set_run_mode(&mut run_mode, RunMode::CreateMissing, "--create-refs"),
            "--resolution" => {
                let value = iter.next().unwrap_or_else(|| {
                    eprintln!("--resolution requires a value like 1920x1080");
                    std::process::exit(1);
                });
                let size = parse_resolution(&value).unwrap_or_else(|e| {
                    eprintln!("--resolution: {e}");
                    std::process::exit(1);
                });
                set_run_mode(
                    &mut run_mode,
                    RunMode::Preview(PreviewSize::Resolution(size)),
                    "--resolution",
                );
            }
            "--scale" => {
                let value = iter.next().unwrap_or_else(|| {
                    eprintln!("--scale requires a positive number (e.g. 2 or 1.5)");
                    std::process::exit(1);
                });
                let scale: f32 = value.parse().unwrap_or_else(|e| {
                    eprintln!("--scale: invalid number ({value:?}): {e}");
                    std::process::exit(1);
                });
                if !scale.is_finite() || scale <= 0.0 {
                    eprintln!("--scale must be a finite positive number, got {scale}");
                    std::process::exit(1);
                }
                set_run_mode(
                    &mut run_mode,
                    RunMode::Preview(PreviewSize::Scale(scale)),
                    "--scale",
                );
            }
            "--benchmark" => args.benchmark = true,
            "--verbose" | "-v" => args.verbose = true,
            "--help" | "-h" => {
                print_help();
                std::process::exit(0);
            }
            other => {
                eprintln!("Unknown argument: {other}");
                print_help();
                std::process::exit(1);
            }
        }
    }
    args.run_mode = run_mode.map_or(RunMode::Compare, |(mode, _flag)| mode);

    validate_args(&args);

    args
}

fn validate_args(args: &Args) {
    // --refs-override only makes sense in Compare mode. In write modes the override
    // folder is curated by hand (see refs-ci/README.md) and auto-writing to it
    // would silently break that convention. Fail loudly instead of silently
    // ignoring the flag. See `77-CI Tests and Release Builds.md`.
    if args.reference_override_dir.is_some() && args.run_mode != RunMode::Compare {
        eprintln!(
            "--refs-override cannot be combined with --update-refs or --create-refs. \
             The override folder is curated manually; drop --refs-override to refresh \
             the primary refs instead."
        );
        std::process::exit(1);
    }
}

fn print_help() {
    println!("Options:");
    #[rustfmt::skip]
    println!("  --kind <KIND>                  Run only tests of a given kind: 'isf', 'irgraph', etc. (repeatable)");
    #[rustfmt::skip]
    println!("  --folder <PATTERN>             Run tests in a specific folder (repeatable, supports * wildcards)");
    #[rustfmt::skip]
    println!("  --file <PATTERN>               Run a specific test by name, without extension (repeatable, supports * wildcards)");
    #[rustfmt::skip]
    println!("  --ignore-kind <PATTERN>        Exclude a kind from the run (repeatable)");
    #[rustfmt::skip]
    println!("  --ignore-folder <PATTERN>      Exclude a folder from the run (repeatable, supports * wildcards)");
    #[rustfmt::skip]
    println!("  --ignore-file <PATTERN>        Exclude a test by name (repeatable, supports * wildcards). Useful for skipping tests that are known broken on the current machine");
    #[rustfmt::skip]
    println!("  --refs <DIR>                   Reference image folder (default: apps/tests/refs/)");
    #[rustfmt::skip]
    println!("  --refs-override <DIR>          Optional folder of override references: any per-test reference here takes precedence; tests without an override fall back to --refs. Used by CI to document shaders that drift between dev GPUs and lavapipe");
    #[rustfmt::skip]
    println!("  --update-refs                  Overwrite all reference images with current output");
    #[rustfmt::skip]
    println!("  --create-refs                  Generate references only for tests that don't have one yet");
    #[rustfmt::skip]
    println!("  --resolution <WxH>             Preview: render every test at this exact size into tmp/, no compare, no refs (e.g. 1920x1080)");
    #[rustfmt::skip]
    println!("  --scale <N>                    Preview: render every test at N times its own size (keeps aspect) into tmp/, no compare, no refs (N > 0, e.g. 2 or 1.5)");
    println!("  --benchmark                    Measure render time for each test");
    println!("  --verbose, -v                  Print each test name as it runs");
    #[rustfmt::skip]
    println!("  --min-ssim <F>                 Minimum mean-SSIM score to accept as a pass, F in [0, 1]");
    println!("  --help, -h                     Show this help");
}

/// Set the run mode, exiting with a conflict message that names both flags if
/// one was already set (only one of --update-refs / --create-refs / --scale /
/// --resolution is allowed per run).
fn set_run_mode(slot: &mut Option<(RunMode, &'static str)>, mode: RunMode, flag: &'static str) {
    if let Some((_, existing)) = slot {
        eprintln!("{flag} conflicts with {existing}: you can only set one run mode at a time");
        std::process::exit(1);
    }
    *slot = Some((mode, flag));
}

fn parse_resolution(value: &str) -> std::result::Result<ImageSize, String> {
    let (width, height) = value
        .split_once('x')
        .ok_or_else(|| format!("expected WxH like 1920x1080, got {value:?}"))?;
    let width: u32 = width
        .parse()
        .map_err(|e| format!("invalid width in {value:?}: {e}"))?;
    let height: u32 = height
        .parse()
        .map_err(|e| format!("invalid height in {value:?}: {e}"))?;
    if width == 0 || height == 0 {
        return Err(format!("width and height must be > 0, got {value:?}"));
    }
    Ok(ImageSize { width, height })
}
