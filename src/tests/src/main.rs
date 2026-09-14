//! Snapshot-test runner for the compiler+runtime stack. Discovers tests per kind
//! (data files for ISF / Shadertoy / models, sharing the layout `test_discovery`
//! enforces; Rust builders for `graph_tests`), renders them headlessly and
//! compares the output against a reference image via SSIM. Run via
//! `cargo run -p tests` from `src/`. Filter with `--test Name` or `--group dir`;
//! see `--help` for the full flag list. Design rationale in
//! `29-Snapshot Test Infrastructure.md`, `77-CI Tests and Release Builds.md`,
//! and `80-Runtime Graph Snapshot Tests.md` (the IrGraph extension).

mod all_tests_to_run;
mod apply_variable_overrides;
mod compare_images;
mod fs;
mod graph_dump;
mod graph_tests;
mod isf_tests;
mod load_variants;
mod model_tests;
mod parse_cli_args;
mod reference_files;
mod run_tests;
mod shadertoy_tests;
mod test_definition;
mod test_discovery;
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

use all_tests_to_run::{all_tests, tests_to_run};
use colored::Colorize;
use fs::remove_files_if;
use reference_files::verify_no_orphan_references;
use run_tests::{TestRunConfig, run_tests};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;
use utils::{ImageSize, plural_suffix};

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
    /// Render at the variant's own resolution. A text test renders nothing, so
    /// every `PreviewSize` is equally moot for it.
    Unspecified,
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

    // Resolve paths relative to the crate root (where Cargo.toml is).
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let reference_dir = crate_dir.join("refs");
    let tmp_dir = crate_dir.join("tmp");

    std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| format!("Failed to create tmp directory: {e}"))?;

    // Orphan detection needs every test, so it runs before filtering. Only in
    // Compare mode: the write modes are how you *repair* a reference set, so
    // refusing to run would leave no way out.
    let all_tests = all_tests()?;
    if args.run_mode == RunMode::Compare {
        verify_no_orphan_references(&all_tests, &reference_dir)?;
        if let Some(refs_override) = &args.refs_override {
            verify_no_orphan_references(&all_tests, refs_override)?;
        }
    }

    let tests = tests_to_run(all_tests, &args.filters)?;
    if tests.is_empty() {
        println!("No tests found.");
        return Ok(ExitCode::SUCCESS);
    }

    let plural = plural_suffix(tests.len());
    let preview_count = 5;
    let names: Vec<&str> = tests
        .iter()
        .take(preview_count)
        .map(|test| test.name.as_str())
        .collect();
    let preview = names.join(", ");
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
        refs_override: args.refs_override.as_deref(),
        tmp_dir: &tmp_dir,
        run_mode: args.run_mode,
        verbose: args.verbose,
        benchmark: args.benchmark,
        graph_dump: args.graph_dump,
        graph_ignore: &args.graph_ignore,
    };
    let (summary, tmp_files_created) = run_tests(tests, &config);

    // Clean the tmp directory *after* the run, keeping only the files this run
    // created: a file that gets recreated every run keeps existing on disk
    // the whole time, so e.g. a VSCode tab pinned on it survives across runs.
    // See `123-Test Runner Tmp Cleanup.md`.
    remove_files_if(&tmp_dir, |file_name| !tmp_files_created.contains(file_name));

    // Print summary
    // Missing references force a FAILURE exit in every mode, so every mode's
    // summary has to be able to say so.
    let missing_references = || {
        (summary.missing_references > 0).then(|| {
            format!(
                "{} missing reference{}",
                summary.missing_references,
                plural_suffix(summary.missing_references)
            )
            .yellow()
            .to_string()
        })
    };
    match args.run_mode {
        RunMode::UpdateRefs | RunMode::CreateMissingRefs => {
            let references = format!(
                "{} reference{} created",
                summary.references_created,
                plural_suffix(summary.references_created)
            )
            .green()
            .to_string();
            let failed = if summary.failed > 0 {
                format!("{} failed", summary.failed).red().to_string()
            } else {
                format!("{} failed", summary.failed)
            };
            print!("Results: {references}, {failed}");
            if let Some(missing) = missing_references() {
                print!(", {missing}");
            }
            println!();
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
            if let Some(missing) = missing_references() {
                print!(", {missing}");
            }
            // How much of the override set this run actually covered - the number a
            // graduating test moves when its image is deleted from that set. Not a
            // failure, so it stays uncoloured.
            if summary.not_in_reference_set > 0 {
                print!(
                    ", {} not in the reference set",
                    summary.not_in_reference_set
                );
            }
            println!();
        }
    }

    println!("Total time: {:.2}s", total_start.elapsed().as_secs_f64());

    let tmp_dir_link = utils::file_link_in_terminal(&tmp_dir);
    let tmp_message = match args.run_mode {
        // The write modes reach here too: only a test's first source writes its
        // reference, the rest are compared against it, so a disagreement between
        // sources lands in `tmp/` during an `--update-refs` run just as it would
        // during a comparison.
        RunMode::Compare | RunMode::UpdateRefs | RunMode::CreateMissingRefs => {
            utils::dir_has_entries(&tmp_dir).then(|| {
                format!("Check differences in {tmp_dir_link}")
                    .yellow()
                    .bold()
                    .to_string()
            })
        }
        RunMode::Preview(_) => Some({
            format!("Previews saved in {tmp_dir_link}")
                .cyan()
                .bold()
                .to_string()
        }),
    };
    if let Some(message) = tmp_message {
        println!("{message}");
    }

    if summary.failed > 0 || summary.missing_references > 0 {
        return Ok(ExitCode::FAILURE);
    }

    Ok(ExitCode::SUCCESS)
}
