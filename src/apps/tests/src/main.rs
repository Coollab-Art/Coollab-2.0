//! Snapshot-test runner for the compiler+runtime stack. Discovers tests from
//! two sources - ISF `.fs` files under `src/isf_tests/` and Rust-defined
//! builders in `irgraph_tests/` (both converge to a `Test`) - renders one frame
//! headlessly for each, and compares the output against a reference image
//! via SSIM. Run via `cargo run -p tests` from `src/`. Filter with `--file Name`
//! or `--folder dir`; see `--help` for the full flag list. Design rationale in
//! `29-Snapshot Test Infrastructure.md`, `77-CI Tests and Release Builds.md`,
//! and `80-Runtime Graph Snapshot Tests.md` (the IrnGraph extension).

mod all_tests_to_run;
mod apply_variable_overrides;
mod compare_images;
mod irgraph_tests;
mod isf_tests;
mod load_test_cases;
mod parse_cli_args;
mod run_tests;
mod shadertoy_tests;
mod test_definition;
mod test_kind;

/// Test-infra error: a plain message string, deliberately NOT `utils::Error`.
/// Keeping the tests decoupled from the engine's error type (which will grow
/// structured variants) means a test only ever carries a human-readable
/// message. The `From` impls let `?` absorb a `utils::Error` (stringified) or an
/// ad-hoc `String`/`&str` with no `.map_err(|e| e.to_string())` at the call site.
#[derive(Debug)]
pub struct TestError(pub String);

impl std::fmt::Display for TestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<utils::Error> for TestError {
    fn from(error: utils::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<String> for TestError {
    fn from(message: String) -> Self {
        Self(message)
    }
}

impl From<&str> for TestError {
    fn from(message: &str) -> Self {
        Self(message.to_owned())
    }
}

/// Test-infra `Result` carrying a `TestError`. Shadowing the prelude `Result` at
/// crate root makes the one-type-param form work crate-wide; for the few
/// two-param uses, write `std::result::Result<T, E>` explicitly.
pub type Result<T> = std::result::Result<T, TestError>;

use all_tests_to_run::all_tests_to_run;
use colored::Colorize;
use run_tests::{TestRunConfig, run_tests};
use std::path::PathBuf;
use std::time::Instant;
use utils::ImageSize;

use crate::parse_cli_args::parse_cli_args;

#[derive(Clone, Copy, PartialEq)]
pub enum RunMode {
    /// Run tests and compare against existing references. Error if a reference is missing.
    Compare,
    /// Overwrite all reference images with current output.
    UpdateAll,
    /// Only process tests whose reference images are missing. Skip tests that already have references.
    CreateMissing,
    /// Render at a custom size and dump to `tmp/` for eyeballing while developing -
    /// no comparison, no reference I/O. Drop the flag to return to normal testing.
    Preview(PreviewSize),
}

#[derive(Clone, Copy, PartialEq)]
pub enum PreviewSize {
    Resolution(ImageSize),
    Scale(f32),
    Unspecified, // Render at normal resolution, or not at all for String tests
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

    let args = parse_cli_args();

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
    if args.run_mode != RunMode::UpdateAll
        && tmp_dir.exists()
        && let Err(e) = std::fs::remove_dir_all(&tmp_dir)
    {
        eprintln!("Warning: failed to clean tmp directory: {e}");
    }
    if let Err(e) = std::fs::create_dir_all(&tmp_dir) {
        eprintln!("Failed to create tmp directory: {e}");
        std::process::exit(1);
    }

    let tests = all_tests_to_run(&args.filters);
    if tests.is_empty() {
        println!("No test files found.");
        return;
    }

    let plural = if tests.len() == 1 { "" } else { "s" };
    let preview_count = 5;
    let files: Vec<&str> = tests
        .iter()
        .take(preview_count)
        .map(|test| test.file.as_str())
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
    match args.run_mode {
        RunMode::UpdateAll => println!("Mode: updating all reference images"),
        RunMode::CreateMissing => println!("Mode: creating missing reference images"),
        RunMode::Preview(_) => println!("Mode: rendering previews into tmp/ (no comparison)"),
        RunMode::Compare => {}
    }

    let config = TestRunConfig {
        reference_dir: &reference_dir,
        reference_override_dir: reference_override_dir.as_deref(),
        tmp_dir: &tmp_dir,
        run_mode: args.run_mode,
        verbose: args.verbose,
        benchmark: args.benchmark,
        tolerance: args.tolerance,
    };
    let summary = run_tests(&tests, &config);

    // Print summary
    match args.run_mode {
        RunMode::UpdateAll | RunMode::CreateMissing => {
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
        // Preview mode needs no "Results" line - the cyan "Previews saved in ..."
        // line below points the dev at the output.
        RunMode::Preview(_) => {}
        RunMode::Compare => {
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

    let tmp_dir_link = utils::file_link_in_terminal(&tmp_dir);
    let tmp_message = match args.run_mode {
        RunMode::Compare => utils::dir_has_entries(&tmp_dir).then(|| {
            format!("Check differences in {tmp_dir_link}")
                .yellow()
                .bold()
                .to_string()
        }),
        RunMode::Preview(_) => Some({
            format!("Previews saved in {tmp_dir_link}")
                .cyan()
                .bold()
                .to_string()
        }),
        RunMode::UpdateAll | RunMode::CreateMissing => None,
    };
    if let Some(message) = tmp_message {
        println!("{message}");
    }

    if summary.failed > 0 || summary.missing_references > 0 {
        std::process::exit(1);
    }
}
