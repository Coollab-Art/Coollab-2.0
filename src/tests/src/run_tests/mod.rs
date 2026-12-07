//! Executes discovered tests: compiles each of a test's sources once, renders
//! every variant's frames headlessly with it, and either compares against a
//! reference, writes one, or dumps a preview to `tmp/` (per `RunMode`) - or,
//! for a checked test, hands its simulation to its check (`checked`). Entry
//! point: [`run_tests`], configured by [`TestRunConfig`]. The test vocabulary it
//! operates on lives in `test_definition`.

mod checked;
mod outcome;
mod produced;
mod soak;
mod source;
mod table_csv;
mod variant;

pub use checked::{CheckRun, Outputs};
pub use outcome::TestsSummary;
pub(crate) use produced::advance;
pub(crate) use source::{CompiledSource, compile_source};
pub(crate) use variant::instantiate;

use crate::RunMode;
use crate::test_definition::TestDef;
use colored::Colorize;
use indicatif::{ProgressBar, ProgressStyle};
use outcome::{PreviewOutcome, TestOutcome, TestResult};
use runtime::Runtime;
use shader_utils::NAGA_STACK_SIZE;
use source::run_test;
use std::collections::HashSet;
use std::ffi::OsString;
use std::io::IsTerminal;
use std::panic::AssertUnwindSafe;
use std::path::Path;
use tasks::Tasks;
use utils::{Result, in_mebibytes};

/// What a test runs on: the GPU it renders with, on this thread, and the
/// workers it compiles on, which naga's GLSL frontend needs the stack of.
pub(crate) struct Machine {
    pub(crate) runtime: Runtime,
    pub(crate) tasks: Tasks,
}

impl Machine {
    pub(crate) fn new() -> Result<Self> {
        Ok(Self {
            runtime: Runtime::new_headless()?,
            tasks: Tasks::new(tasks::Config {
                worker_stack_size: Some(NAGA_STACK_SIZE),
                ..tasks::Config::default()
            })?,
        })
    }
}

/// Configuration shared by every layer of a test run. Built once in `main` and
/// threaded by reference all the way down; the leaf comparison helpers take only
/// the fields they need (`tmp_dir`) rather than the whole config.
pub struct TestRunConfig<'a> {
    pub reference_dir: &'a Path,
    /// Read references from here instead of `reference_dir`, and render each frame
    /// at that reference's own size (`--refs-override`). Compare-mode only, and
    /// never written to. No fallback to `reference_dir`: a frame with no image here
    /// is simply not part of this comparison, which is what lets an image be dropped
    /// from the set once we match it - see `152-Model Reference Sets.md`.
    pub refs_override: Option<&'a Path>,
    pub tmp_dir: &'a Path,
    pub run_mode: RunMode,
    pub verbose: bool,
    /// Each test on an empty cache store, instead of the one every test shares.
    pub isolated: bool,
    /// Print what the runtime counted making each frame.
    pub print_counters: bool,
    /// Capture each compared frame in the graphics debugger that launched
    /// the run.
    pub capture: bool,
    pub graph_dump: Option<usize>,
    pub graph_ignore: &'a [String],
}

impl TestRunConfig<'_> {
    /// Where references are read from. Writing always targets `reference_dir`,
    /// which is safe because `--refs-override` is rejected in the write modes.
    pub(super) fn reference_dir_to_read(&self) -> &Path {
        self.refs_override.unwrap_or(self.reference_dir)
    }
}

/// Runs every test and returns the results, plus the set of file names written
/// into `tmp/` (tmp is flat) so the caller can delete stale leftovers.
pub fn run_tests(
    tests: Vec<TestDef>,
    config: &TestRunConfig,
) -> Result<(TestsSummary, HashSet<OsString>)> {
    let mut summary = TestsSummary::default();
    let mut machine = Machine::new()?;
    {
        // What a failure on another machine's GPU needs first.
        let info = machine.runtime.gpu().adapter.get_info();
        let (caps, _) = machine.runtime.memory_caps_and_use();
        println!(
            "GPU: {} ({:?}, {:?}), cache caps: {:.0} MiB on the GPU, {:.0} MiB in RAM",
            info.name,
            info.backend,
            info.device_type,
            in_mebibytes(caps.vram),
            in_mebibytes(caps.ram)
        );
    }
    let mut tmp_files_created: HashSet<OsString> = HashSet::new();

    // Every source renders every variant and every one of its frames, so the
    // source count is the one uniform multiplier - frame counts already vary from
    // variant to variant. A checked test's variant is one step, whatever frames
    // its check runs.
    let total = tests
        .iter()
        .map(|def| {
            let steps_per_source = match def.check {
                Some(_) => def.variants.len(),
                None => (def.variants.iter())
                    .map(|variant| variant.clock.frames().len())
                    .sum::<usize>(),
            };
            def.sources.len() * steps_per_source
        })
        .sum::<usize>();

    // Progress bar only makes sense for a TTY (local dev). In CI / piped output
    // its ANSI cursor-clear escapes can wipe the failure lines we print in
    // between bar redraws, hiding the per-test SSIM scores from the CI log.
    // None when not a TTY: callers use plain println instead.
    let progress_bar: Option<ProgressBar> = std::io::stderr()
        .is_terminal()
        .then(|| make_progress_bar(total as u64));

    for test in tests {
        if config.isolated {
            machine.runtime.clear_caches();
        }
        let label = test.label(None);
        // A panic - a bug in a builder, the compiler, the runtime, a check -
        // fails its test alone, as libtest's do, rather than the whole run: the
        // exception GENERAL.md makes to never catching a panic.
        let ran = std::panic::catch_unwind(AssertUnwindSafe(|| {
            run_test(
                &mut machine,
                test,
                config,
                &progress_bar,
                &mut tmp_files_created,
            )
        }));
        let results = match ran {
            Ok(results) => results,
            Err(payload) => {
                // Nothing the panic left half-done - an encoder recording, a
                // cache entry half-written, a worker mid-compile - reaches the
                // next test.
                machine.tasks.shutdown();
                machine = Machine::new()?;
                vec![TestResult {
                    display_name: label,
                    outcome: TestOutcome::Failed(format!(
                        "panicked: {}",
                        utils::panic_message(&*payload)
                    )),
                }]
            }
        };

        for result in &results {
            summary.record(result);
            if let Some(line) = format_result_line(result, config.run_mode, config.verbose) {
                match &progress_bar {
                    Some(progress_bar) => progress_bar.println(line),
                    None => println!("{line}"),
                }
            }
        }
    }
    if let Some(progress_bar) = &progress_bar {
        progress_bar.finish_and_clear();
    }

    machine.tasks.shutdown();

    Ok((summary, tmp_files_created))
}

fn format_result_line(result: &TestResult, run_mode: RunMode, verbose: bool) -> Option<String> {
    let name = result.display_name.bold();
    match &result.outcome {
        TestOutcome::Passed { ssim } => verbose.then(|| {
            let score = match ssim {
                Some(ssim) => format!(" (SSIM {ssim:.3})"),
                None => String::new(),
            };
            format!("  {}: {name}{score}", "SUCCESS".green())
        }),
        TestOutcome::Failed(message) => Some(format!("  {}: {name}: {message}", "FAILURE".red())),
        TestOutcome::Skipped(reason) => Some(format!("  {}: {name}: {reason}", "SKIPPED".yellow())),
        // Advising `--create-refs` inside a run that already is one would send the
        // dev in a circle. There, the reference is missing because the source that
        // owns it never wrote one - all of a test's sources share a single reference
        // and only the first writes it, so a later source is what reports the hole
        // the first one left.
        TestOutcome::MissingReference => Some(match run_mode {
            RunMode::Compare | RunMode::Preview(_) => format!(
                "  {}: {name}: run with --create-refs to generate it",
                "MISSING REFERENCE".yellow()
            ),
            RunMode::UpdateRefs | RunMode::CreateMissingRefs => format!(
                "  {}: {name}: its reference was not written - fix the failure reported \
                 above for this test's first source, which is the one that writes it",
                "MISSING REFERENCE".yellow()
            ),
        }),
        // Verbose-only: an override set is *expected* to be partial, so on a big one
        // these would drown the failures that are the point of the run.
        TestOutcome::NotInReferenceSet => {
            verbose.then(|| format!("  {}: {name}", "NOT IN REFERENCE SET".dimmed()))
        }
        TestOutcome::ReferenceCreated => None,
        // The image line only reports a size, so it stays out of the way unless
        // asked for; the text one carries the snapshot itself, which is the whole
        // thing a preview run was started to look at.
        TestOutcome::Preview(PreviewOutcome::Image { rendered_size }) => verbose.then(|| {
            format!(
                "  {}: {name} ({}x{})",
                "PREVIEW".cyan(),
                rendered_size.width(),
                rendered_size.height(),
            )
        }),
        TestOutcome::Preview(PreviewOutcome::Text(text)) => {
            let line = format!("  {}: {name}", "PREVIEW".cyan());
            Some(match text {
                Some(text) => format!("{line}\n{text}"),
                None => line,
            })
        }
    }
}

fn make_progress_bar(total: u64) -> ProgressBar {
    let progress_bar = ProgressBar::new(total);
    let style = ProgressStyle::with_template("[{bar:30}] {pos}/{len}: {msg}")
        .unwrap() // a hardcoded template: it parses at startup or never
        .progress_chars("=> ");
    progress_bar.set_style(style);
    progress_bar
}
