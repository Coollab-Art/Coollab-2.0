use crate::{
    PreviewSize, RunMode, all_tests_to_run::Filters, compare_images::ComparisonTolerance,
    test_kind::Kind,
};
use colored::Colorize;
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

    let mut iter = std::env::args().skip(1).peekable();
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
            "--update-refs" => set_run_mode(&mut run_mode, RunMode::UpdateRefs, "--update-refs"),
            "--create-refs" => {
                set_run_mode(&mut run_mode, RunMode::CreateMissingRefs, "--create-refs")
            }
            "--preview" => {
                // Optional value: only consume the next token if it isn't another flag.
                let preview_size = match iter.peek() {
                    Some(value) if !value.starts_with("--") => {
                        let value = iter.next().unwrap(); // unwrap() is safe: just peeked Some
                        if let Some(resolution) = parse_resolution(&value) {
                            PreviewSize::Resolution(resolution)
                        } else if let Some(scale) = parse_scale(&value) {
                            PreviewSize::Scale(scale)
                        } else {
                            eprintln!(
                                "--preview can either have no argument, or something of the form `1920x1080` or `*2`"
                            );
                            std::process::exit(1);
                        }
                    }
                    _ => PreviewSize::Unspecified, // no arg, or the next token is another flag
                };
                set_run_mode(&mut run_mode, RunMode::Preview(preview_size), "--preview");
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

fn print_help() {
    struct HelpOption {
        arg: &'static str,
        description: &'static str,
    }
    let options = [
        HelpOption {
            arg: "--kind <KIND>",
            description: "Run only tests of a given kind: 'isf', 'irgraph', etc. (repeatable)",
        },
        HelpOption {
            arg: "--folder <PATTERN>",
            description: "Run tests in a specific folder (repeatable, supports * wildcards)",
        },
        HelpOption {
            arg: "--file <PATTERN>",
            description: "Run a specific test by name, without extension (repeatable, supports * wildcards)",
        },
        HelpOption {
            arg: "--ignore-kind <PATTERN>",
            description: "Exclude a kind from the run (repeatable)",
        },
        HelpOption {
            arg: "--ignore-folder <PATTERN>",
            description: "Exclude a folder from the run (repeatable, supports * wildcards)",
        },
        HelpOption {
            arg: "--ignore-file <PATTERN>",
            description: "Exclude a test by name (repeatable, supports * wildcards). Useful for skipping tests that are known broken on the current machine",
        },
        HelpOption {
            arg: "--refs <DIR>",
            description: "Reference image folder (default: apps/tests/refs/)",
        },
        HelpOption {
            arg: "--refs-override <DIR>",
            description: "Optional folder of override references: any per-test reference here takes precedence; tests without an override fall back to --refs. Used by CI to document shaders that drift between dev GPUs and lavapipe",
        },
        HelpOption {
            arg: "--update-refs",
            description: "Overwrite all reference images with current output",
        },
        HelpOption {
            arg: "--create-refs",
            description: "Generate references only for tests that don't have one yet",
        },
        HelpOption {
            arg: "--preview <WxH>|<*N>|<nothing>",
            description: "Preview: render every test into tmp/, no compare, no refs update",
        },
        HelpOption {
            arg: "--benchmark",
            description: "Measure render time for each test",
        },
        HelpOption {
            arg: "--verbose, -v",
            description: "Print each test name as it runs",
        },
        HelpOption {
            arg: "--min-ssim <F>",
            description: "Minimum mean-SSIM score to accept as a pass, F in [0, 1]",
        },
        HelpOption {
            arg: "--help, -h",
            description: "Show this help",
        },
    ];

    let arg_width = options
        .iter()
        .map(|option| option.arg.len())
        .max()
        .unwrap_or(0);

    println!("Options:");
    for option in &options {
        // Pad the plain arg to the column width *before* bolding, so the bold ANSI escape codes don't count toward the width.
        println!(
            "  {}  {}",
            format!("{:<arg_width$}", option.arg).bold(),
            option.description
        );
    }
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
