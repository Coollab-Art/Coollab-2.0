//! Snapshot-test runner for the compiler+runtime stack. Discovers tests from
//! two sources - ISF `.fs` files under `isf-tests/` and Rust-defined
//! `RuntimeGraphTestSpec`s in `rtgraph_tests/` - renders one frame
//! headlessly for each, and compares the output against a reference image
//! via SSIM. Run via `cargo run -p tests` from `src/`. Filter with `--file Name`
//! or `--folder dir`; see `--help` for the full flag list. Design rationale in
//! `29-Snapshot Test Infrastructure.md`, `77-CI Tests and Release Builds.md`,
//! and `80-Runtime Graph Snapshot Tests.md` (the runtime-graph extension).

mod test_config_json;
mod test_isf;
mod test_runner;
mod rtgraph_tests;

/// Test-infra `Result` with plain `String` errors instead of `utils::Error`.
/// Shadowing the prelude `Result` at crate root makes the one-type-param
/// form work crate-wide; for the few two-param uses, write
/// `std::result::Result<T, E>` explicitly.
pub type Result<T> = std::result::Result<T, String>;

use colored::Colorize;
use std::path::PathBuf;
use std::time::Instant;
use test_runner::*;

struct Args {
    filters: Filters,
    reference_dir: Option<PathBuf>,
    reference_override_dir: Option<PathBuf>,
    reference_mode: ReferenceMode,
    verbose: bool,
    benchmark: bool,
    tolerance: ComparisonTolerance,
}

fn print_help() {
    println!("Options:");
    #[rustfmt::skip]
    println!("  --folder <PATTERN>             Run tests in a specific folder (repeatable, supports * wildcards)");
    #[rustfmt::skip]
    println!("  --file <PATTERN>               Run a specific test by name, without extension (repeatable, supports * wildcards)");
    #[rustfmt::skip]
    println!("  --kind <KIND>                  Run only tests of a given kind: 'isf' or 'rtgraph' (repeatable)");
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
    println!("  --benchmark                    Measure render time for each test");
    println!("  --verbose, -v                  Print each test name as it runs");
    #[rustfmt::skip]
    println!("  --min-ssim <F>                 Minimum mean-SSIM score to accept as a pass, F in [0, 1] (default 1.0, strict). Set < 1.0 in CI to absorb cross-GPU drift");
    println!("  --help, -h                     Show this help");
}

fn parse_args() -> Args {
    let mut args = Args {
        filters: Filters::default(),
        reference_dir: None,
        reference_override_dir: None,
        reference_mode: ReferenceMode::Compare,
        verbose: false,
        benchmark: false,
        tolerance: ComparisonTolerance::STRICT,
    };

    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--folder" => {
                if let Some(value) = iter.next() {
                    args.filters.folders.push(value);
                } else {
                    eprintln!("--folder requires a value");
                    std::process::exit(1);
                }
            }
            "--file" => {
                if let Some(value) = iter.next() {
                    args.filters.files.push(value);
                } else {
                    eprintln!("--file requires a value");
                    std::process::exit(1);
                }
            }
            "--kind" => {
                let value = iter.next().unwrap_or_else(|| {
                    eprintln!("--kind requires a value ('isf' or 'rtgraph')");
                    std::process::exit(1);
                });
                let kind = Kind::from_arg(&value).unwrap_or_else(|e| {
                    eprintln!("--kind: {e}");
                    std::process::exit(1);
                });
                args.filters.kinds.push(kind);
            }
            "--ignore-folder" => {
                if let Some(value) = iter.next() {
                    args.filters.ignore_folders.push(value);
                } else {
                    eprintln!("--ignore-folder requires a value");
                    std::process::exit(1);
                }
            }
            "--ignore-file" => {
                if let Some(value) = iter.next() {
                    args.filters.ignore_files.push(value);
                } else {
                    eprintln!("--ignore-file requires a value");
                    std::process::exit(1);
                }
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
            "--update-refs" => args.reference_mode = ReferenceMode::UpdateAll,
            "--create-refs" => args.reference_mode = ReferenceMode::CreateMissing,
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

    args
}

fn main() {
    let total_start = Instant::now();

    // Pin the working directory to the crate root so test data referenced by a
    // relative path (e.g. a LoadImage `source` variable like
    // "test-images/foo.png") resolves the same way no matter how the binary was
    // launched - from `src/`, the repo root, or CI. The runner's own paths are
    // already crate-root-relative (see `reference_dir`/`tmp_dir` below), so this
    // only fixes up CWD-relative paths that flow in through test data.
    if let Err(e) = std::env::set_current_dir(env!("CARGO_MANIFEST_DIR")) {
        eprintln!("Failed to set the working directory to the crate root: {e}");
        std::process::exit(1);
    }

    let args = parse_args();

    // --refs-override only makes sense in Compare mode. In write modes the override
    // folder is curated by hand (see refs-ci/README.md) and auto-writing to it
    // would silently break that convention. Fail loudly instead of silently
    // ignoring the flag. See `77-CI Tests and Release Builds.md`.
    if args.reference_override_dir.is_some() && args.reference_mode != ReferenceMode::Compare {
        eprintln!(
            "--refs-override cannot be combined with --update-refs or --create-refs. \
             The override folder is curated manually; drop --refs-override to refresh \
             the primary refs instead."
        );
        std::process::exit(1);
    }

    // Resolve paths relative to the crate root (where Cargo.toml is). CLI paths
    // are resolved relative to the crate root too, so callers can use short names
    // like `--refs refs-ci` and still hit the in-crate folder regardless of cwd.
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let reference_dir = args
        .reference_dir
        .as_ref()
        .map_or_else(|| crate_dir.join("refs"), |path| crate_dir.join(path));
    let reference_override_dir = args
        .reference_override_dir
        .as_ref()
        .map(|path| crate_dir.join(path));
    let tmp_dir = crate_dir.join("tmp");

    // Clean the tmp directory on start, except in UpdateAll mode where the user
    // walks through tmp images one by one and promotes the okay ones to refs.
    if args.reference_mode != ReferenceMode::UpdateAll
        && tmp_dir.exists()
        && let Err(e) = std::fs::remove_dir_all(&tmp_dir)
    {
        eprintln!("Warning: failed to clean tmp directory: {e}");
    }
    if let Err(e) = std::fs::create_dir_all(&tmp_dir) {
        eprintln!("Failed to create tmp directory: {e}");
        std::process::exit(1);
    }

    let tests = discover_tests(&args.filters);
    if tests.is_empty() {
        println!("No test files found.");
        return;
    }

    let plural = if tests.len() == 1 { "" } else { "s" };
    let preview_count = 5;
    let files: Vec<&str> = tests
        .iter()
        .take(preview_count)
        .map(|test| test.file())
        .collect();
    let preview = files.join(", ");
    if tests.len() <= preview_count {
        println!("Running {} test{plural}: {preview}", tests.len());
    } else {
        let remaining = tests.len() - preview_count;
        println!(
            "Running {} test{plural}: {preview} (and {remaining} more)",
            tests.len()
        );
    }
    match args.reference_mode {
        ReferenceMode::UpdateAll => println!("Mode: updating all reference images"),
        ReferenceMode::CreateMissing => println!("Mode: creating missing reference images"),
        ReferenceMode::Compare => {}
    }

    let config = TestRunConfig {
        reference_dir: &reference_dir,
        reference_override_dir: reference_override_dir.as_deref(),
        tmp_dir: &tmp_dir,
        reference_mode: args.reference_mode,
        verbose: args.verbose,
        benchmark: args.benchmark,
        tolerance: args.tolerance,
    };
    let summary = run_all_tests(&tests, &config);

    // Print summary
    match args.reference_mode {
        ReferenceMode::UpdateAll | ReferenceMode::CreateMissing => {
            let references = format!(
                "{} reference{} created",
                summary.references_created,
                if summary.references_created == 1 {
                    ""
                } else {
                    "s"
                }
            )
            .green()
            .to_string();
            let failed = if summary.failed > 0 {
                format!("{} failed", summary.failed).red().to_string()
            } else {
                format!("{} failed", summary.failed)
            };
            println!("Results: {references}, {failed}");
        }
        ReferenceMode::Compare => {
            let passed = if summary.passed > 0 {
                format!("{} passed", summary.passed).green().to_string()
            } else {
                format!("{} passed", summary.passed)
            };
            let failed = if summary.failed > 0 {
                format!("{} failed", summary.failed).red().to_string()
            } else {
                format!("{} failed", summary.failed)
            };
            print!("Results: {passed}, {failed}");
            if summary.missing_references > 0 {
                let missing = format!(
                    "{} missing reference{}",
                    summary.missing_references,
                    if summary.missing_references == 1 {
                        ""
                    } else {
                        "s"
                    }
                )
                .yellow()
                .to_string();
                print!(", {missing}");
            }
            println!();
        }
    }

    println!("Total time: {:.2}s", total_start.elapsed().as_secs_f64());

    if args.reference_mode != ReferenceMode::UpdateAll && utils::dir_has_entries(&tmp_dir) {
        println!(
            "{}",
            format!("Check differences in {}", tmp_dir.display())
                .yellow()
                .bold()
        );
    }

    if summary.failed > 0 || summary.missing_references > 0 {
        std::process::exit(1);
    }
}
