//! Snapshot-test runner for the compiler+runtime stack, and its benchmark.
//! Discovers tests per kind (data files for ISF / Shadertoy / models, sharing
//! the layout `test_discovery` enforces; Rust builders for `graph_tests`),
//! renders them headlessly and compares the output against a reference image
//! via SSIM. Run via `cargo run -p tests` from `src/`
//! ([`run_snapshot_suite`]); `cargo bench -p tests` times every test instead
//! ([`run_benchmark`]). Filter with `--test Name` or `--group dir`;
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
mod apply_variable_overrides;
mod benchmarking;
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

/// The engine's error, for the test infrastructure too: a test failure is
/// whatever `Display` says, and an internal error (`ErrorKind::Internal`)
/// is a bug the suite must never let through quietly.
pub use utils::{Error, Result};

/// What a failure prints: the one line, or everything (the backtrace too)
/// for a bug in our own code, since a dev is the one reading.
pub fn describe_error(error: &Error) -> String {
    match error.kind() {
        utils::ErrorKind::User | utils::ErrorKind::Unsupported => error.to_string(),
        utils::ErrorKind::Internal => error.details(),
    }
}

use all_tests_to_run::{all_tests, tests_to_run};
use colored::Colorize;
use fs::remove_files_if;
use profiler::{Recording, ScopeRecorder, Trace};
use reference_files::verify_no_orphan_references;
use run_tests::{TestRunConfig, TestsSummary, run_tests};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;
use test_definition::TestDef;
use utils::{ImageSize, ResultExt, plural_suffix};

use crate::parse_cli_args::{Args, parse_cli_args};
use tracing_subscriber::layer::SubscriberExt;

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
        eprintln!("{}", format!("ERROR: {}", describe_error(&error)).red());
        ExitCode::FAILURE
    })
}

/// Makes `paths` absolute, as named from where the run was launched, then
/// moves to the crate root, so test data referenced by a relative path (e.g.
/// a LoadImage `source` variable like "test-images/foo.png") resolves the same
/// way no matter how the binary was launched - from `src/`, the repo root, or
/// CI. The runner's own paths are already crate-root-relative.
// TODO(Tests) resolve test data against the crate root where it is read
// instead, so a path flag needs no fix-up and the process keeps the directory
// it was launched from.
pub(crate) fn move_to_crate_root(paths: &mut [&mut Option<PathBuf>]) -> Result<()> {
    for path in paths.iter_mut().filter_map(|path| path.as_mut()) {
        *path = std::path::absolute(&*path).context("the current directory is unreadable")?;
    }
    std::env::set_current_dir(env!("CARGO_MANIFEST_DIR"))
        .context("Failed to set the working directory to the crate root")
}

fn run() -> Result<ExitCode> {
    let total_start = Instant::now();

    let mut args = parse_cli_args()?;
    move_to_crate_root(&mut [&mut args.scope_timings_out, &mut args.trace_out])?;
    if args.capture && runtime::graphics_debugger().is_none() {
        return Err(utils::user_error!("`--capture` needs a graphics debugger, and none is attached").fix(
            "run the tests from RenderDoc, in a debug build: `renderdoccmd capture -w target/debug/tests.exe --capture ...`",
        ));
    }

    let scope_recording = start_recording_scopes(&args);

    // Resolve paths relative to the crate root (where Cargo.toml is).
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let reference_dir = crate_dir.join("refs");
    let tmp_dir = crate_dir.join("tmp");

    std::fs::create_dir_all(&tmp_dir).context("Failed to create tmp directory")?;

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
        write_recorded_scopes(recording, &args);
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

/// With `--scope-timings-out` or `--trace-out`, a recording of every scope
/// from now on, its recorder installed as the global subscriber: the tests
/// app has no other.
fn start_recording_scopes(args: &Args) -> Option<Recording> {
    if args.scope_timings_out.is_none() && args.trace_out.is_none() {
        return None;
    }
    let recorder = ScopeRecorder::new();
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(recorder.layer()))
        .expect("the tests app installs no other subscriber");
    Some(recorder.start(Trace::keep_if(args.trace_out.is_some())))
}

fn write_recorded_scopes(recording: Recording, args: &Args) {
    let report = recording.finish();
    if let Some(path) = &args.scope_timings_out {
        let json = serde_json::to_string_pretty(&report).expect("a scope report serializes");
        write_output(path, json.as_bytes()).expect("the scope timings can be written");
        println!("Scope timings written to {}", path.display());
    }
    if let Some(path) = &args.trace_out {
        let trace = report.chrome_trace().expect("the recording kept its trace");
        write_output(path, trace.as_bytes()).expect("the trace can be written");
        println!("Trace written to {}", path.display());
    }
}

/// Writes a file the run was asked for, creating its folder.
pub(crate) fn write_output(path: &Path, bytes: &[u8]) -> Result<()> {
    utils::write_atomically(path, bytes)
}
