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
mod fs;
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
use fs::remove_files_if;
use run_tests::{TestRunConfig, run_tests};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;
use utils::ImageSize;

use crate::parse_cli_args::parse_cli_args;

#[derive(Clone, Copy, PartialEq)]
pub enum RunMode {
    /// Run tests and compare against existing references. Error if a reference is missing.
    Compare,
    /// Overwrite reference images with current output.
    UpdateRefs,
    CreateMissingRefs,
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

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{}", format!("ERROR: {e}").red());
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode> {
    let total_start = Instant::now();

    // Pin the working directory to the crate root so test data referenced by a
    // relative path (e.g. a LoadImage `source` variable like
    // "test-images/foo.png") resolves the same way no matter how the binary was
    // launched - from `src/`, the repo root, or CI. The runner's own paths are
    // already crate-root-relative (see `reference_dir`/`tmp_dir` below), so this
    // only fixes up CWD-relative paths that flow in through test data.
    std::env::set_current_dir(env!("CARGO_MANIFEST_DIR"))
        .map_err(|e| format!("Failed to set the working directory to the crate root: {e}"))?;

    let args = parse_cli_args()?;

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

    std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| format!("Failed to create tmp directory: {e}"))?;

    let tests = all_tests_to_run(&args.filters)?;
    if tests.is_empty() {
        println!("No test files found.");
        return Ok(ExitCode::SUCCESS);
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
        RunMode::Compare => {}
        RunMode::UpdateRefs => println!("Mode: updating all reference images"),
        RunMode::CreateMissingRefs => println!("Mode: creating missing reference images"),
        RunMode::Preview(_) => println!("Mode: rendering previews into tmp/ (no comparison)"),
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
    let (summary, tmp_files_created) = run_tests(&tests, &config);

    // Clean the tmp directory *after* the run, keeping only the files this run
    // created: a file that gets recreated every run keeps existing on disk
    // the whole time, so e.g. a VSCode tab pinned on it survives across runs.
    // See `123-Test Runner Tmp Cleanup.md`.
    remove_files_if(&tmp_dir, |file_name| {
        !tmp_files_created.contains(file_name)
    });

    // Print summary
    match args.run_mode {
        RunMode::UpdateRefs | RunMode::CreateMissingRefs => {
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
        RunMode::UpdateRefs | RunMode::CreateMissingRefs => None,
    };
    if let Some(message) = tmp_message {
        println!("{message}");
    }

    if summary.failed > 0 || summary.missing_references > 0 {
        return Ok(ExitCode::FAILURE);
    }

    Ok(ExitCode::SUCCESS)
}
