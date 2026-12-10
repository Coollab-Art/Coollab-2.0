//! Snapshot-test runner for the compiler+runtime stack, and its benchmark.
//! Discovers tests per kind (data files for ISF / models, sharing
//! the layout `test_discovery` enforces; Rust builders for `graph_tests`, and
//! for `coollab_tests`, a project of Coollab's own formats built as the
//! editor's preview builds it), renders them headlessly and compares the
//! output against a reference: an image via SSIM, a text or a Table's CSV
//! exactly - or, for a checked test, asserts properties of what its graph
//! gives. Run via `cargo run -p tests` from `src/`
//! ([`run_snapshot_suite`]); `cargo bench -p tests` times every test instead,
//! a checked one's frames from frame 0, its check aside ([`run_benchmark`]). Filter with `--test Name` or `--group dir`;
//! see `--help` for the full flag list. Design rationale in
//! `29-Snapshot Test Infrastructure.md`, `77-CI Tests and Release Builds.md`,
//! and `80-Runtime Graph Snapshot Tests.md` (the IrGraph extension).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a dev-only tool: failing loudly and printing to the terminal is what it is for"
)]

mod all_tests_to_run;
mod benchmarking;
mod compare_images;
mod coollab_tests;
mod fs;
mod graph_dump;
mod graph_tests;
mod isf_tests;
mod load_variants;
mod model_tests;
mod parse_cli_args;
mod particle_properties;
mod reference_files;
mod run_tests;
mod test_definition;
mod test_discovery;
mod test_inputs;
mod test_kind;

/// The engine's error, for the test infrastructure too: a test failure is
/// whatever `Display` says, and an internal error (`ErrorKind::Internal`)
/// is a bug the suite must never let through quietly.
pub use utils::{Error, Result};

/// Fails a checked test's check, with the message formatted from the rest,
/// unless `condition` holds: say what was measured and what was expected.
#[macro_export]
macro_rules! verify {
    ($condition:expr, $($message:tt)+) => {
        // Bound first: `!` straight on a float comparison reads as its opposite, which it isn't
        // for a NaN (`clippy::neg_cmp_op_on_partial_ord`).
        let holds: bool = $condition;
        if !holds {
            return Err(::utils::user_error!($($message)+));
        }
    };
}

/// What a failure prints: everything about the error - its kind, its fixes, its cause, the
/// backtrace of a bug - not only its one-line form, since a dev is the one reading.
pub fn describe_error(error: &Error) -> String {
    error.details().trim_end().to_owned()
}

/// Whether a test that ended with `error` is one this machine's GPU cannot run, lacking a
/// feature or a limit it needs (`runtime::GpuFeatureMissing`): skipped, counted neither passed
/// nor failed. Keyed on what the GPU has, never on where the tests run.
pub(crate) fn is_beyond_the_gpu(error: &Error) -> bool {
    error.find::<runtime::GpuFeatureMissing>().is_some()
}

use all_tests_to_run::{all_tests, tests_to_run};
use colored::Colorize;
use fs::remove_files_if;
use reference_files::verify_no_orphan_references;
use run_tests::{TestRunConfig, TestsSummary, run_tests};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;
use test_definition::TestDef;
use utils::{ImageSize, ResultExt, plural_suffix};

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

pub use benchmarking::run_benchmark;

/// The snapshot suite: `cargo run -p tests`.
pub fn run_snapshot_suite() -> ExitCode {
    exit_code(run())
}

/// What a run's binary exits with, its error printed.
pub(crate) fn exit_code(result: Result<ExitCode>) -> ExitCode {
    result.unwrap_or_else(|error| {
        // The whole run failed: everything, the fixes it proposes included.
        eprintln!("{}", format!("ERROR: {}", error.details().trim_end()).red());
        ExitCode::FAILURE
    })
}

/// Makes `paths` absolute, as named from where the run was launched, then
/// moves to the crate root, so test data referenced by a relative path (e.g.
/// a LoadImage `source` input like "test-images/foo.png") resolves the same
/// way no matter how the binary was launched - from `src/`, the repo root, or
/// CI. The runner's own paths are already crate-root-relative.
// TODO(Tests) resolve test data against the crate root where it is read
// instead, so a path flag needs no fix-up and the process keeps the directory
// it was launched from.
pub(crate) fn move_to_crate_root(paths: &mut [&mut Option<PathBuf>]) -> Result<()> {
    for path in paths.iter_mut().filter_map(|path| path.as_mut()) {
        *path = std::path::absolute(&*path).context("the current directory is unreadable")?;
    }
    enter_crate_root()
}

/// Makes the crate root the working directory, where the tests are found.
pub(crate) fn enter_crate_root() -> Result<()> {
    std::env::set_current_dir(env!("CARGO_MANIFEST_DIR"))
        .context("Failed to set the working directory to the crate root")
}

fn run() -> Result<ExitCode> {
    let total_start = Instant::now();

    let mut args = parse_cli_args()?;
    move_to_crate_root(&mut [
        &mut args.scopes.scope_timings_out,
        &mut args.scopes.trace_out,
    ])?;
    if args.capture {
        runtime::verify_graphics_debugger().context("capturing with `--capture`")?;
    }

    let scope_recording = args.scopes.start_recording()?;

    // Resolve paths relative to the crate root (where Cargo.toml is).
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let reference_dir = crate_dir.join("refs");
    let tmp_dir = crate_dir.join("tmp");

    utils::create_folder(&tmp_dir)?;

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

    print_run_preview(&tests, args.run_mode);

    let config = TestRunConfig {
        reference_dir: &reference_dir,
        refs_override: args.refs_override.as_deref(),
        tmp_dir: &tmp_dir,
        run_mode: args.run_mode,
        verbose: args.verbose,
        isolated: args.isolated,
        print_counters: args.print_counters,
        capture: args.capture,
        graph_dump: args.graph_dump,
        graph_ignore: &args.graph_ignore,
    };
    let (summary, tmp_files_created) = run_tests(tests, &config)?;

    // Clean the tmp directory *after* the run, keeping only the files this run
    // created: a file that gets recreated every run keeps existing on disk
    // the whole time, so e.g. a VSCode tab pinned on it survives across runs.
    // See `123-Test Runner Tmp Cleanup.md`.
    remove_files_if(&tmp_dir, |file_name| !tmp_files_created.contains(file_name));

    print_summary(&summary, args.run_mode);

    println!("Total time: {:.2}s", total_start.elapsed().as_secs_f64());
    if let Some(recording) = scope_recording {
        args.scopes.write(recording)?;
    }

    if let Some(message) = tmp_message(args.run_mode, &tmp_dir) {
        println!("{message}");
    }

    if summary.failed > 0 || summary.missing_references > 0 {
        return Ok(ExitCode::FAILURE);
    }

    Ok(ExitCode::SUCCESS)
}

/// What the run is about to do: how many tests, the first few names, the mode.
fn print_run_preview(tests: &[TestDef], run_mode: RunMode) {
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
    match run_mode {
        RunMode::Compare => {}
        RunMode::UpdateRefs => println!("Mode: updating all reference images"),
        RunMode::CreateMissingRefs => println!("Mode: creating missing reference images"),
        RunMode::Preview(_) => println!("Mode: rendering previews into tmp/ (no comparison)"),
    }
}

/// The results line of the mode the run was in.
fn print_summary(summary: &TestsSummary, run_mode: RunMode) {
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
    // Never a failure, nor a pass: what this machine's GPU cannot run.
    let skipped = || {
        (summary.skipped > 0).then(|| {
            format!("{} skipped by the GPU", summary.skipped)
                .yellow()
                .to_string()
        })
    };
    match run_mode {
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
            if let Some(skipped) = skipped() {
                print!(", {skipped}");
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
            if let Some(skipped) = skipped() {
                print!(", {skipped}");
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
}

/// Where to look in `tmp/` after the run, when there is anything to see.
fn tmp_message(run_mode: RunMode, tmp_dir: &Path) -> Option<String> {
    let tmp_dir_link = utils::file_link_in_terminal(tmp_dir);
    match run_mode {
        // The write modes reach here too: only a test's first source writes its
        // reference, the rest are compared against it, so a disagreement between
        // sources lands in `tmp/` during an `--update-refs` run just as it would
        // during a comparison.
        RunMode::Compare | RunMode::UpdateRefs | RunMode::CreateMissingRefs => {
            utils::dir_has_entries(tmp_dir)
                .expect("tmp/ was created at startup")
                .then(|| {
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
    }
}

/// Writes a file the run was asked for, creating its folder.
pub(crate) fn write_output(path: &Path, bytes: &[u8]) -> Result<()> {
    utils::write_atomically(path, bytes)
}
