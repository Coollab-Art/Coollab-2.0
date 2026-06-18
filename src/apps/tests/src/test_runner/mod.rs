mod apply_variable_overrides;
mod discovery;
mod image_comparison;
mod reference_files;

pub use discovery::{Filters, discover_tests};
pub use image_comparison::ComparisonTolerance;

use apply_variable_overrides::apply_variable_overrides;
use image_comparison::compare_images;
use reference_files::{find_stale_references, full_test_case_name, remove_reference_files};

use crate::Result;
use crate::irgraph_tests::IrGraphTestSpec;
use crate::test_config_json::TestCase;
use crate::test_isf::{build_isf_graph, isf_relative_dir};
use colored::Colorize;
use compiler_backend::ir::IrGraph;
use indicatif::{ProgressBar, ProgressStyle};
use runtime::Runtime;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use utils::ImageSize;
use values::prelude::*;
use variables::prelude::*;

/// One discovered test, ready to run. Both variants flow through the same
/// `run_test` -> `run_single_test_case` pipeline. ISF tests get their graph
/// from the compiler; IrGraph tests build it directly in Rust. Both
/// load their test cases at discovery time (eagerly from the sidecar JSON5
/// for ISF, or already on `IrGraphTestSpec` for IrGraph).
pub enum Test {
    Isf {
        path: PathBuf,
        test_cases: Vec<TestCase>,
    },
    IrGraph(IrGraphTestSpec),
}

impl Test {
    /// File name as it appears in reference image filenames and CLI `--file` filters.
    pub fn file(&self) -> &str {
        match self {
            Test::Isf { path, .. } => path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("<unknown>"),
            Test::IrGraph(spec) => spec.file,
        }
    }

    /// Folder for `--folder` / `--ignore-folder` matching, "/"-separated.
    /// Panics on a malformed ISF path (programming bug - `collect_isf_files`
    /// only returns descendants of the root).
    pub fn relative_dir(&self) -> String {
        match self {
            Test::Isf { path, .. } => isf_relative_dir(path),
            Test::IrGraph(spec) => spec.folder.to_owned(),
        }
    }

    /// True if any segment of the test's `relative_dir` is `failing` -
    /// ISF tests under `isf-tests/failing/`, IrGraph tests under
    /// `irgraph_tests/failing/`, future Lua/Python tests with the
    /// same convention. Failing tests are skipped by default and only run
    /// when filters explicitly target them.
    pub fn is_in_failing_folder(&self) -> bool {
        self.relative_dir()
            .split('/')
            .any(|segment| segment == "failing")
    }

    /// Cases to render for this test (resolution + frames + variable
    /// overrides). Loaded once at discovery so a malformed sidecar fails
    /// before any test runs, instead of mid-suite.
    pub fn test_cases(&self) -> &[TestCase] {
        match self {
            Test::Isf { test_cases, .. } => test_cases,
            Test::IrGraph(spec) => &spec.test_cases,
        }
    }

    /// Test kind for the `--kind` filter. The two kinds share the same
    /// `folder` namespace (so `--folder failing` matches both); `--kind`
    /// is the orthogonal axis when you specifically want one kind only.
    pub fn kind(&self) -> Kind {
        match self {
            Test::Isf { .. } => Kind::Isf,
            Test::IrGraph(_) => Kind::IrGraph,
        }
    }
}

/// Test kind, the variant axis behind `--kind`. ISF tests live under
/// `isf-tests/` and compile through the shader pipeline; IrGraph tests
/// are Rust-defined builders under `irgraph_tests/`. CLI accepts the
/// short forms (`isf`, `irgraph`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Isf,
    IrGraph,
}

impl Kind {
    /// Parse a `--kind` CLI argument. Returns an `Err` with a user-facing
    /// message when the value isn't recognised.
    pub fn from_arg(arg: &str) -> Result<Self> {
        match arg {
            "isf" => Ok(Kind::Isf),
            "irgraph" => Ok(Kind::IrGraph),
            other => Err(format!(
                "unknown test kind '{other}'. Use one of: 'isf', 'irgraph'"
            )),
        }
    }
}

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

/// Requested preview render size. `Scale` multiplies each case's own resolution
/// (keeps aspect ratio); `Resolution` overrides every case to an exact size.
#[derive(Clone, Copy, PartialEq)]
pub enum PreviewSize {
    Scale(f32),
    Resolution(ImageSize),
}

pub struct TestResult {
    /// Same string used as the reference image stem (see `full_test_case_name`):
    /// `{test_name}[-{case_id}][-frame{n}]`. Reused verbatim for CLI output
    /// so what you see in the terminal matches the filename on disk.
    pub full_test_case_name: String,
    pub outcome: TestOutcome,
    /// Time spent in `runtime.render()` for this frame (only measured in benchmark mode).
    pub render_duration: Option<Duration>,
}

pub enum TestOutcome {
    /// Comparison ran and met the SSIM threshold.
    Passed {
        ssim: f64,
    },
    /// Either an SSIM mismatch or any other failure (render/IO/compile error message).
    Failed(String),
    MissingReference,
    ReferenceCreated,
    /// Rendered to `tmp/` for eyeballing (preview mode); not compared.
    Preview {
        rendered_size: ImageSize,
    },
}

#[derive(Default)]
pub struct TestsSummary {
    pub passed: u32,
    pub failed: u32,
    pub missing_references: u32,
    pub references_created: u32,
}

/// Configuration shared by every layer of a test run. Built once in `main` and
/// threaded by reference through `run_all_tests` -> `run_isf_tests` ->
/// `run_single_test_case`. Leaf comparison helpers take only the fields they
/// need (`tmp_dir`, `tolerance`) rather than the whole config.
///
/// `reference_override_dir` is checked before `reference_dir`: if a per-test
/// override reference exists in that folder, the runner uses it; otherwise it
/// falls back to `reference_dir`. CI uses this to keep a sparse set of
/// lavapipe-specific override references on top of the primary dev-GPU
/// references (only shaders that genuinely differ between renderers).
pub struct TestRunConfig<'a> {
    pub reference_dir: &'a Path,
    pub reference_override_dir: Option<&'a Path>,
    pub tmp_dir: &'a Path,
    pub run_mode: RunMode,
    pub verbose: bool,
    pub benchmark: bool,
    pub tolerance: ComparisonTolerance,
}

impl TestsSummary {
    fn record(&mut self, result: &TestResult) {
        match &result.outcome {
            TestOutcome::Passed { .. } => self.passed += 1,
            TestOutcome::Failed(_) => self.failed += 1,
            TestOutcome::MissingReference => self.missing_references += 1,
            TestOutcome::ReferenceCreated => self.references_created += 1,
            TestOutcome::Preview { .. } => {}
        }
    }
}

pub fn run_all_tests(tests: &[Test], config: &TestRunConfig) -> TestsSummary {
    let mut summary = TestsSummary::default();
    let mut all_results: Vec<TestResult> = Vec::new();
    let mut runtime = Runtime::new_headless();

    // Progress bar only makes sense for a TTY (local dev). In CI / piped output
    // its ANSI cursor-clear escapes can wipe the failure lines we print in
    // between bar redraws, hiding the per-test SSIM scores from the CI log.
    // None when not a TTY: callers use plain println instead.
    let progress_bar: Option<ProgressBar> = std::io::stderr()
        .is_terminal()
        .then(|| make_progress_bar(tests.len() as u64));

    for (test_index, test) in tests.iter().enumerate() {
        if let Some(progress_bar) = &progress_bar {
            progress_bar.set_position(test_index as u64 + 1);
            progress_bar.set_message(test.file().to_owned());
        }

        let results = run_test(&mut runtime, test, config);

        for result in &results {
            summary.record(result);
            if let Some(line) = format_result_line(result, config.verbose) {
                match &progress_bar {
                    Some(progress_bar) => progress_bar.println(line),
                    None => println!("{line}"),
                }
            }
        }
        all_results.extend(results);
    }
    if let Some(progress_bar) = &progress_bar {
        progress_bar.finish_and_clear();
    }

    if config.benchmark {
        print_benchmark_results(&all_results);
    }

    summary
}

fn format_result_line(result: &TestResult, verbose: bool) -> Option<String> {
    let name = result.full_test_case_name.bold();
    match &result.outcome {
        TestOutcome::Passed { ssim } => {
            verbose.then(|| format!("  {}: {name} (SSIM {ssim:.3})", "SUCCESS".green()))
        }
        TestOutcome::Failed(message) => Some(format!("  {}: {name}: {message}", "FAILURE".red())),
        TestOutcome::MissingReference => Some(format!(
            "  {}: {name}: run with --create-refs to generate it",
            "MISSING REFERENCE".yellow()
        )),
        TestOutcome::ReferenceCreated => None,
        TestOutcome::Preview { rendered_size } => verbose.then(|| {
            format!(
                "  {}: {name} -> tmp/{}-preview.png ({}x{})",
                "PREVIEW".cyan(),
                result.full_test_case_name,
                rendered_size.width,
                rendered_size.height,
            )
        }),
    }
}

fn print_benchmark_results(results: &[TestResult]) {
    let mut benchmarked: Vec<_> = results
        .iter()
        .filter_map(|r| {
            r.render_duration
                .map(|duration| (&r.full_test_case_name, duration))
        })
        .collect();

    // Sort slowest first
    benchmarked.sort_by_key(|entry| std::cmp::Reverse(entry.1));

    println!("Benchmark results (slowest first):");
    let mut total = Duration::ZERO;
    for (name, duration) in &benchmarked {
        println!("  {:>8.2}ms  {name}", duration.as_secs_f64() * 1000.0);
        total += *duration;
    }
    println!("  Total render time: {:.2}s", total.as_secs_f64());
}

fn make_progress_bar(total: u64) -> ProgressBar {
    let progress_bar = ProgressBar::new(total);
    let style = ProgressStyle::with_template("[{bar:30}] {pos}/{len}: {msg}")
        .unwrap() // unwrap() is safe: hardcoded template, parses at startup or never
        .progress_chars("=> ");
    progress_bar.set_style(style);
    progress_bar
}

fn run_test(runtime: &mut Runtime, test: &Test, config: &TestRunConfig) -> Vec<TestResult> {
    let test_name = test.file().to_owned();
    let fail_early = |message: String| -> Vec<TestResult> {
        vec![TestResult {
            full_test_case_name: test_name.clone(),
            outcome: TestOutcome::Failed(message),
            render_duration: None,
        }]
    };

    let test_cases = test.test_cases();

    // Both kinds build the graph once and reuse it for every case; cases differ
    // only by the variable overrides applied to the blackboard at render time.
    let prebuilt_graph = match test {
        Test::Isf { path, .. } => match build_isf_graph(path) {
            Ok(graph) => graph,
            Err(message) => return fail_early(message),
        },
        Test::IrGraph(spec) => match (spec.build)() {
            Ok(graph) => graph,
            Err(message) => {
                return fail_early(format!("Graph builder '{}' failed: {message}", spec.file));
            }
        },
    };

    // In UpdateAll mode, wipe stale refs (so removed test cases don't linger)
    // and the tmp diffs (so the user's manual review queue isn't polluted by
    // diffs we're about to overwrite).
    if config.run_mode == RunMode::UpdateAll {
        remove_reference_files(config.reference_dir, &test_name, |path, e| {
            panic!(
                "Failed to delete old reference file '{}':\n{e}",
                path.display()
            )
        });
        remove_reference_files(config.tmp_dir, &test_name, |path, e| {
            eprintln!(
                "Warning: failed to delete tmp file '{}': {e}",
                path.display()
            )
        });
    }

    // In Compare mode, check for stale reference images that don't match any current test case/frame.
    if config.run_mode == RunMode::Compare
        && let Some(stale) = find_stale_references(&test_name, test_cases, config.reference_dir)
    {
        return fail_early(format!(
            "Stale reference images found (test cases may have changed). Run with --update-refs to fix. Stale files: {}",
            stale.join(", ")
        ));
    }

    // `is_single_unnamed_case` drops the `-case<idx>` segment from ref filenames
    // when the test has exactly one case and that case has no name, so most
    // single-case tests get the clean `{test_name}.png` form.
    let is_single_unnamed_case = test_cases.len() == 1 && test_cases[0].name.is_none();

    let mut results = Vec::new();
    for (case_index, test_case) in test_cases.iter().enumerate() {
        let name_for_frame = |frame: Option<u32>| {
            full_test_case_name(
                &test_name,
                case_index,
                test_case,
                is_single_unnamed_case,
                frame,
            )
        };
        let graph_desc = prebuilt_graph.clone();
        results.extend(run_single_test_case(
            runtime,
            &graph_desc,
            test_case,
            name_for_frame,
            config,
        ));
    }
    results
}

fn run_single_test_case(
    runtime: &mut Runtime,
    graph_desc: &IrGraph,
    test_case: &TestCase,
    name_for_frame: impl Fn(Option<u32>) -> String,
    config: &TestRunConfig,
) -> Vec<TestResult> {
    let mut results = Vec::new();

    let failed = |frame: Option<u32>, message: String| TestResult {
        full_test_case_name: name_for_frame(frame),
        outcome: TestOutcome::Failed(message),
        render_duration: None,
    };

    // Reset the runtime, preserving the expensive wgpu context.
    // In benchmark mode, reset GPU caches so each test starts fair.
    runtime.reset(config.benchmark /* reset_gpu_caches */);

    // Lower the IR graph to the executable desc, then set it (after reset, to
    // regenerate resources).
    let desc = match compiler_backend::ir::lower(graph_desc) {
        Ok(desc) => desc,
        Err(e) => {
            results.push(failed(None, format!("Failed to lower graph: {e}")));
            return results;
        }
    };
    // Build the blackboard before setting the graph so preload can resolve
    // variable-driven inputs (e.g. a LoadImage path from a variable).
    let mut blackboard = match build_test_blackboard(graph_desc, test_case) {
        Ok(b) => b,
        Err(e) => {
            results.push(failed(None, e));
            return results;
        }
    };

    if let Err(e) = runtime.set_op_sequence(&desc, &blackboard) {
        results.push(failed(None, format!("Failed to set op sequence: {e}")));
        return results;
    }

    let render_size = match config.run_mode {
        RunMode::Preview(PreviewSize::Scale(scale)) => ImageSize {
            width: ((test_case.width as f32 * scale).round() as u32).max(1),
            height: ((test_case.height as f32 * scale).round() as u32).max(1),
        },
        RunMode::Preview(PreviewSize::Resolution(size)) => size,
        RunMode::Compare | RunMode::UpdateAll | RunMode::CreateMissing => ImageSize {
            width: test_case.width,
            height: test_case.height,
        },
    };

    // Sort frames so we can render them in order, only advancing forward.
    let mut sorted_frames = test_case.frames.clone();
    sorted_frames.sort();

    let mut current_frame: u32 = 0;

    for &target_frame in &sorted_frames {
        let frame_name = name_for_frame(Some(target_frame));
        let reference_image_name = format!("{frame_name}.png");
        let primary_reference_path = config.reference_dir.join(&reference_image_name);
        // Compare against the curated override (e.g. refs-ci/) when one exists for
        // this filename, else the primary ref. Writes always target the primary -
        // the override is curated by hand, not generated.
        let override_reference_path = config
            .reference_override_dir
            .map(|dir| dir.join(&reference_image_name))
            .filter(|path| path.exists());
        let effective_reference_path = override_reference_path
            .as_ref()
            .unwrap_or(&primary_reference_path);

        if config.run_mode == RunMode::CreateMissing && primary_reference_path.exists() {
            continue;
        }

        let (cpu_image, render_duration) = match render_up_to_target_frame(
            runtime,
            &mut blackboard,
            render_size,
            &mut current_frame,
            target_frame,
            config.benchmark,
        ) {
            Ok(out) => out,
            Err(message) => {
                results.push(failed(Some(target_frame), message));
                return results;
            }
        };

        let outcome = match config.run_mode {
            RunMode::Compare => compare_with_reference(
                &cpu_image,
                effective_reference_path,
                config.tmp_dir,
                &frame_name,
                config.tolerance,
            ),
            RunMode::UpdateAll | RunMode::CreateMissing => {
                save_reference(
                    &cpu_image,
                    config.reference_dir,
                    &primary_reference_path,
                    config.verbose,
                );
                TestOutcome::ReferenceCreated
            }
            RunMode::Preview(_) => {
                save_preview(&cpu_image, config.tmp_dir, &frame_name);
                TestOutcome::Preview {
                    rendered_size: render_size,
                }
            }
        };

        results.push(TestResult {
            full_test_case_name: frame_name,
            outcome,
            render_duration,
        });

        current_frame = target_frame + 1;
    }

    results
}

/// Locks Date/Time to fixed values so renders are deterministic, then applies
/// the test case's variable overrides.
fn build_test_blackboard(graph_desc: &IrGraph, test_case: &TestCase) -> Result<Blackboard> {
    let mut blackboard = Blackboard::default();

    for (id, desc) in &graph_desc.variables {
        blackboard.register(id.clone(), desc.clone());
    }
    blackboard.for_each_mut(&mut |_, named_variable| {
        match &mut named_variable.value {
            ValueWithMetadata::Date(value, metadata) => {
                *value = DateValue(glam::Vec4::new(
                    2026.0, 1.0, 15.0, 43200.0, /* noon (12 * 3600) */
                ));
                metadata.auto_update = false;
            }
            ValueWithMetadata::Time(_, metadata) => {
                metadata.timestep = TimestepMode::fixed_from_seconds(1.0 / 60.0);
            }
            _ => {}
        }
    });

    if !test_case.variables.is_empty() {
        apply_variable_overrides(&mut blackboard, &test_case.variables)
            .map_err(|e| format!("Failed to apply variable overrides: {e}"))?;
    }

    Ok(blackboard)
}

/// Advance the runtime up to `target_frame` (rendering and discarding intermediate frames),
/// then render and read back the target frame as a CPU image. The benchmark timing only
/// covers the target render - intermediates are warm-up.
fn render_up_to_target_frame(
    runtime: &mut Runtime,
    blackboard: &mut Blackboard,
    render_size: ImageSize,
    current_frame: &mut u32,
    target_frame: u32,
    benchmark: bool,
) -> Result<(image::RgbaImage, Option<Duration>)> {
    while *current_frame < target_frame {
        runtime.update_variables(blackboard);
        runtime
            .render(blackboard, render_size)
            .map_err(|e| format!("Failed to render intermediate frame {current_frame}: {e}"))?;
        *current_frame += 1;
    }

    runtime.update_variables(blackboard);
    let start = benchmark.then(Instant::now);
    let image_data = runtime
        .render(blackboard, render_size)
        .map_err(|e| format!("Failed to render: {e}"))?;
    let render_duration = start.map(|s| s.elapsed());

    let cpu_image = runtime
        .to_cpu_image_rgba8(&image_data)
        .map_err(|e| format!("Failed to get cpu data: {e}"))?;

    Ok((cpu_image, render_duration))
}

fn save_reference(
    cpu_image: &image::RgbaImage,
    reference_folder: &Path,
    reference_path: &Path,
    verbose: bool,
) {
    std::fs::create_dir_all(reference_folder)
        .unwrap_or_else(|err| panic!("Failed to create folders '{reference_folder:?}': {err}"));
    cpu_image.save(reference_path).unwrap_or_else(|err| {
        panic!(
            "Failed to save reference image '{}': {err}",
            reference_path.display()
        )
    });
    if verbose {
        println!("  Updated reference: '{}'", reference_path.display());
    }
}

/// Save a preview render into `tmp/` for eyeballing. No comparison, no reference
/// touched - the per-test PREVIEW line (see `format_result_line`) points the dev at it.
fn save_preview(cpu_image: &image::RgbaImage, tmp_dir: &Path, frame_name: &str) {
    let preview_path = tmp_dir.join(format!("{frame_name}-preview.png"));
    cpu_image.save(&preview_path).unwrap_or_else(|err| {
        panic!(
            "Failed to save preview image '{}': {err}",
            preview_path.display()
        )
    });
}

fn compare_with_reference(
    cpu_image: &image::RgbaImage,
    reference_path: &Path,
    tmp_dir: &Path,
    full_test_case_name: &str,
    tolerance: ComparisonTolerance,
) -> TestOutcome {
    let reference_image = match image::open(reference_path) {
        Ok(img) => img,
        Err(_) => {
            return TestOutcome::MissingReference;
        }
    };
    let reference_pixels = reference_image.to_rgba8();

    let comparison = compare_images(cpu_image, &reference_pixels, tolerance);

    if comparison.passed {
        TestOutcome::Passed {
            ssim: comparison.ssim,
        }
    } else {
        // Save failed image and copy reference for easy comparison
        let new_path = tmp_dir.join(format!("{full_test_case_name}-new.png"));
        let reference_copy_path = tmp_dir.join(format!("{full_test_case_name}-reference.png"));

        cpu_image
            .save(&new_path)
            .unwrap_or_else(|err| panic!("Failed to save image '{}': {err}", new_path.display()));

        std::fs::copy(reference_path, &reference_copy_path).unwrap_or_else(|err| {
            panic!(
                "Failed to copy reference image '{}': {err}",
                reference_copy_path.display()
            )
        });

        TestOutcome::Failed(format!("SSIM {:.3}", comparison.ssim))
    }
}
