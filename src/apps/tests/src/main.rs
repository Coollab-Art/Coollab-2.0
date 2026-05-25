//! Snapshot-test runner for the compiler+runtime stack. Walks the `tests/`
//! folder of input files, compiles each through the active compiler, renders
//! one frame headlessly, and compares the output against a reference image.
//! Run via `cargo run -p tests` from `src/`. Filter with `--file Name`
//! or `--folder dir`. See `29-Snapshot Test Infrastructure.md`.

mod apply_variables;
mod image_comparison;
mod test_config_json;
mod test_runner;

use colored::Colorize;
use image_comparison::ComparisonTolerance;
use std::path::PathBuf;
use std::time::Instant;
use test_runner::*;

struct Args {
    folders: Vec<String>,
    files: Vec<String>,
    ignore_folders: Vec<String>,
    ignore_files: Vec<String>,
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
    println!("  --ignore-folder <PATTERN>      Exclude a folder from the run (repeatable, supports * wildcards)");
    #[rustfmt::skip]
    println!("  --ignore-file <PATTERN>        Exclude a test by name (repeatable, supports * wildcards). Used by CI to exclude tests that drift on lavapipe");
    #[rustfmt::skip]
    println!("  --update-refs                  Overwrite all reference images with current output");
    #[rustfmt::skip]
    println!("  --create-refs                  Generate references only for tests that don't have one yet");
    println!("  --benchmark                    Measure render time for each test");
    println!("  --verbose, -v                  Print each test name as it runs");
    #[rustfmt::skip]
    println!("  --max-channel-diff <N>         Per-pixel tolerance: pixels with max channel diff <= N are not counted as differing (default 0)");
    #[rustfmt::skip]
    println!("  --max-pixel-diff-fraction <F>  Test passes when the fraction of differing pixels is <= F, where F is in [0, 1] (default 0)");
    println!("  --help, -h                     Show this help");
}

fn parse_args() -> Args {
    let mut args = Args {
        folders: Vec::new(),
        files: Vec::new(),
        ignore_folders: Vec::new(),
        ignore_files: Vec::new(),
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
                    args.folders.push(value);
                } else {
                    eprintln!("--folder requires a value");
                    std::process::exit(1);
                }
            }
            "--file" => {
                if let Some(value) = iter.next() {
                    args.files.push(value);
                } else {
                    eprintln!("--file requires a value");
                    std::process::exit(1);
                }
            }
            "--ignore-folder" => {
                if let Some(value) = iter.next() {
                    args.ignore_folders.push(value);
                } else {
                    eprintln!("--ignore-folder requires a value");
                    std::process::exit(1);
                }
            }
            "--ignore-file" => {
                if let Some(value) = iter.next() {
                    args.ignore_files.push(value);
                } else {
                    eprintln!("--ignore-file requires a value");
                    std::process::exit(1);
                }
            }
            "--max-channel-diff" => {
                let value = iter.next().unwrap_or_else(|| {
                    eprintln!("--max-channel-diff requires a value (0-255)");
                    std::process::exit(1);
                });
                args.tolerance.max_channel_diff = value.parse().unwrap_or_else(|e| {
                    eprintln!("--max-channel-diff: invalid u8 ({value:?}): {e}");
                    std::process::exit(1);
                });
            }
            "--max-pixel-diff-fraction" => {
                let value = iter.next().unwrap_or_else(|| {
                    eprintln!("--max-pixel-diff-fraction requires a value in [0, 1]");
                    std::process::exit(1);
                });
                let parsed: f64 = value.parse().unwrap_or_else(|e| {
                    eprintln!("--max-pixel-diff-fraction: invalid float ({value:?}): {e}");
                    std::process::exit(1);
                });
                if !(0.0..=1.0).contains(&parsed) {
                    eprintln!("--max-pixel-diff-fraction must be in [0, 1], got {parsed}");
                    std::process::exit(1);
                }
                args.tolerance.max_pixel_diff_fraction = parsed;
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
    let args = parse_args();

    // Resolve paths relative to the crate root (where Cargo.toml is)
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let res_dir = crate_dir.join("test-files");
    let reference_dir = crate_dir.join("refs");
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

    let files = discover_isf_files(
        &res_dir,
        &args.folders,
        &args.files,
        &args.ignore_folders,
        &args.ignore_files,
    );
    if files.is_empty() {
        println!("No test files found.");
        return;
    }

    let plural = if files.len() == 1 { "" } else { "s" };
    let preview_count = 5;
    let names: Vec<&str> = files
        .iter()
        .take(preview_count)
        .filter_map(|p| p.file_stem().and_then(|s| s.to_str()))
        .collect();
    let preview = names.join(", ");
    if files.len() <= preview_count {
        println!("Running {} test file{plural}: {preview}", files.len());
    } else {
        let remaining = files.len() - preview_count;
        println!(
            "Running {} test file{plural}: {preview} (and {remaining} more)",
            files.len()
        );
    }
    match args.reference_mode {
        ReferenceMode::UpdateAll => println!("Mode: updating all reference images"),
        ReferenceMode::CreateMissing => println!("Mode: creating missing reference images"),
        ReferenceMode::Compare => {}
    }
    println!();

    let config = TestRunConfig {
        reference_dir: &reference_dir,
        tmp_dir: &tmp_dir,
        reference_mode: args.reference_mode,
        verbose: args.verbose,
        benchmark: args.benchmark,
        tolerance: args.tolerance,
    };
    let summary = run_all_tests(&files, &config);

    // Print summary
    println!();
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
