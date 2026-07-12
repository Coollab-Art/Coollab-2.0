//! Executes discovered tests: builds each graph once, renders every case's
//! frames headlessly, and either compares against a reference, writes one, or
//! dumps a preview to `tmp/` (per `RunMode`). The test vocabulary it operates on
//! lives in `test_definition`.

use crate::Result;
use crate::apply_variable_overrides::apply_variable_overrides;
use crate::compare_images::{ComparisonTolerance, compare_images};
use crate::fs::remove_files_if;
use crate::test_definition::{TestCase, TestDef};
use crate::{PreviewSize, RunMode};
use colored::Colorize;
use compiler_backend::ir::Ir;
use indicatif::{ProgressBar, ProgressStyle};
use runtime::{Runtime, register_system_variables};
use std::collections::HashSet;
use std::ffi::OsString;
use std::io::IsTerminal;
use std::path::Path;
use std::time::{Duration, Instant};
use utils::ImageSize;
use values::prelude::*;
use variables::prelude::*;

/// Configuration shared by every layer of a test run. Built once in `main` and
/// threaded by reference through `run_tests` -> `run_test` ->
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

/// Runs every test and returns the results, plus the set of file names written
/// into `tmp/` (tmp is flat) so the caller can delete stale leftovers.
pub fn run_tests(tests: &[TestDef], config: &TestRunConfig) -> (TestsSummary, HashSet<OsString>) {
    let mut summary = TestsSummary::default();
    let mut all_results: Vec<TestResult> = Vec::new();
    let mut runtime = Runtime::new_headless();
    let mut tmp_files_created: HashSet<OsString> = HashSet::new();

    let total = tests
        .iter()
        .map(|def| {
            def.test_cases
                .iter()
                .map(|case| case.frames.len())
                .sum::<usize>()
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
        let results = run_test(
            &mut runtime,
            test,
            config,
            &progress_bar,
            &mut tmp_files_created,
        );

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

    (summary, tmp_files_created)
}

fn format_result_line(result: &TestResult, verbose: bool) -> Option<String> {
    let name = result.ref_file_name.bold();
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
                "  {}: {name} -> tmp/{}.png ({}x{})",
                "PREVIEW".cyan(),
                result.ref_file_name,
                rendered_size.width,
                rendered_size.height,
            )
        }),
    }
}

fn print_benchmark_results(results: &[TestResult]) {
    let mut benchmarked: Vec<_> = results
        .iter()
        .filter_map(|result| {
            result
                .render_duration
                .map(|duration| (&result.ref_file_name, duration))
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

fn run_test(
    runtime: &mut Runtime,
    test: &TestDef,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> Vec<TestResult> {
    let test_name = test.file.clone();
    let fail_early = |message: String| -> Vec<TestResult> {
        vec![TestResult {
            ref_file_name: test_name.clone(),
            outcome: TestOutcome::Failed(message),
            render_duration: None,
        }]
    };

    let test_cases = &test.test_cases;

    // The graph is built once and reused for every case; cases differ only by
    // the variable overrides applied to the blackboard at render time.
    let prebuilt_graph = match (test.build_irgraph)() {
        Ok(graph) => graph,
        Err(message) => return fail_early(message.to_string()),
    };

    // In write modes, wipe stale refs (ones whose test case/frame no longer
    // exists) so removed cases don't linger. Valid refs are kept: UpdateRefs
    // overwrites them anyway, CreateMissingRefs deliberately leaves them.
    // (Stale tmp diffs are handled by the post-run cleanup in `main`.)
    if matches!(
        config.run_mode,
        RunMode::UpdateRefs | RunMode::CreateMissingRefs
    ) {
        let expected = expected_ref_file_names(test);
        remove_files_if(config.reference_dir, |file_name| {
            file_name.to_str().is_some_and(|file_name| {
                test.is_ref_file(file_name) && !expected.contains(file_name)
            })
        });
    }

    // In Compare mode, check for stale reference images that don't match any current test case/frame.
    if config.run_mode == RunMode::Compare
        && let Some(stale) = find_stale_references(test, config.reference_dir)
    {
        return fail_early(format!(
            "Stale reference images found (test cases may have changed). Run with --update-refs to fix. Stale files: {}",
            stale.join(", ")
        ));
    }

    let mut results = Vec::new();
    for (case_index, test_case) in test_cases.iter().enumerate() {
        let calc_ref_file_name = |frame: Option<u32>| test.ref_file_name(case_index, frame);
        let graph_desc = prebuilt_graph.clone();
        results.extend(run_single_test_case(
            runtime,
            &graph_desc,
            test_case,
            calc_ref_file_name,
            config,
            progress_bar,
            tmp_files_created,
        ));
    }
    results
}

fn run_single_test_case(
    runtime: &mut Runtime,
    ir: &Ir,
    test_case: &TestCase,
    calc_ref_file_name: impl Fn(Option<u32>) -> String,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> Vec<TestResult> {
    let mut results = Vec::new();

    let failed = |frame: Option<u32>, message: String| TestResult {
        ref_file_name: calc_ref_file_name(frame),
        outcome: TestOutcome::Failed(message),
        render_duration: None,
    };

    // Reset the runtime, preserving the expensive wgpu context.
    // In benchmark mode, reset GPU caches so each test starts fair.
    runtime.reset(config.benchmark /* reset_gpu_caches */);

    // Lower the IR graph to the executable desc, then set it (after reset, to
    // regenerate resources).
    let desc = match compiler_backend::ir::lower(&ir.node) {
        Ok(desc) => desc,
        Err(e) => {
            results.push(failed(None, format!("Failed to lower graph: {e}")));
            return results;
        }
    };
    // Build the blackboard before setting the graph so preload can resolve
    // variable-driven inputs (e.g. a LoadImage path from a variable).
    let mut blackboard = match build_test_blackboard(ir, test_case) {
        Ok(b) => b,
        Err(e) => {
            results.push(failed(None, e.to_string()));
            return results;
        }
    };

    if let Err(e) = runtime.set_op_sequence(&desc, &blackboard) {
        results.push(failed(None, format!("Failed to set op sequence: {e}")));
        return results;
    }

    let render_size = match config.run_mode {
        RunMode::Preview(PreviewSize::Resolution(size)) => size,
        RunMode::Preview(PreviewSize::Scale(scale)) => ImageSize {
            width: ((test_case.width as f32 * scale).round() as u32).max(1),
            height: ((test_case.height as f32 * scale).round() as u32).max(1),
        },
        RunMode::Preview(PreviewSize::Unspecified)
        | RunMode::Compare
        | RunMode::UpdateRefs
        | RunMode::CreateMissingRefs => ImageSize {
            width: test_case.width,
            height: test_case.height,
        },
    };

    // Sort frames so we can render them in order, only advancing forward.
    let mut sorted_frames = test_case.frames.clone();
    sorted_frames.sort();

    let mut current_frame: u32 = 0;

    for &target_frame in &sorted_frames {
        let ref_file_name = calc_ref_file_name(Some(target_frame));
        if let Some(progress_bar) = &progress_bar {
            progress_bar.set_position(progress_bar.position() + 1);
            progress_bar.set_message(ref_file_name.clone());
        }
        let reference_image_name = format!("{ref_file_name}.png");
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

        if config.run_mode == RunMode::CreateMissingRefs && primary_reference_path.exists() {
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
                results.push(failed(Some(target_frame), message.to_string()));
                return results;
            }
        };

        let outcome = match config.run_mode {
            RunMode::Compare => compare_with_reference(
                &cpu_image,
                effective_reference_path,
                config.tmp_dir,
                &ref_file_name,
                config.tolerance,
                tmp_files_created,
            ),
            RunMode::UpdateRefs | RunMode::CreateMissingRefs => {
                save_reference(
                    &cpu_image,
                    config.reference_dir,
                    &primary_reference_path,
                    config.verbose,
                );
                TestOutcome::ReferenceCreated
            }
            RunMode::Preview(_) => {
                save_preview(
                    &cpu_image,
                    config.tmp_dir,
                    &ref_file_name,
                    tmp_files_created,
                );
                TestOutcome::Preview {
                    rendered_size: render_size,
                }
            }
        };

        results.push(TestResult {
            ref_file_name,
            outcome,
            render_duration,
        });

        current_frame = target_frame + 1;
    }

    results
}

/// The `.png` file names every ref this test's cases/frames should produce.
fn expected_ref_file_names(def: &TestDef) -> HashSet<String> {
    def.test_cases
        .iter()
        .enumerate()
        .flat_map(|(case_index, test_case)| {
            test_case
                .frames
                .iter()
                .map(move |&frame| format!("{}.png", def.ref_file_name(case_index, Some(frame))))
        })
        .collect()
}

fn find_stale_references(def: &TestDef, reference_dir: &Path) -> Option<Vec<String>> {
    if !reference_dir.exists() {
        return None;
    }

    let expected = expected_ref_file_names(def);

    let entries = std::fs::read_dir(reference_dir).ok()?;
    let stale: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            if def.is_ref_file(&name) && !expected.contains(&name) {
                Some(name)
            } else {
                None
            }
        })
        .collect();

    if stale.is_empty() { None } else { Some(stale) }
}

/// Locks Date/Time to fixed values so renders are deterministic, then applies
/// the test case's variable overrides.
fn build_test_blackboard(ir: &Ir, test_case: &TestCase) -> Result<Blackboard> {
    let mut blackboard = Blackboard::default();

    register_system_variables(&mut blackboard);
    for (id, desc) in ir.variables() {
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
        let link = utils::file_link_in_terminal(reference_path);
        println!("  Updated reference: {link}");
    }
}

/// Save a preview render into `tmp/` for eyeballing. No comparison, no reference touched.
fn save_preview(
    cpu_image: &image::RgbaImage,
    tmp_dir: &Path,
    frame_name: &str,
    tmp_files_created: &mut HashSet<OsString>,
) {
    let file_name = format!("{frame_name}.png");
    let preview_path = tmp_dir.join(&file_name);
    cpu_image.save(&preview_path).unwrap_or_else(|err| {
        panic!(
            "Failed to save preview image '{}': {err}",
            preview_path.display()
        )
    });
    tmp_files_created.insert(file_name.into());
}

fn compare_with_reference(
    cpu_image: &image::RgbaImage,
    reference_path: &Path,
    tmp_dir: &Path,
    full_test_case_name: &str,
    tolerance: ComparisonTolerance,
    tmp_files_created: &mut HashSet<OsString>,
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
        let new_name = format!("{full_test_case_name}-new.png");
        let reference_copy_name = format!("{full_test_case_name}-reference.png");
        let new_path = tmp_dir.join(&new_name);
        let reference_copy_path = tmp_dir.join(&reference_copy_name);

        cpu_image
            .save(&new_path)
            .unwrap_or_else(|err| panic!("Failed to save image '{}': {err}", new_path.display()));

        std::fs::copy(reference_path, &reference_copy_path).unwrap_or_else(|err| {
            panic!(
                "Failed to copy reference image '{}': {err}",
                reference_copy_path.display()
            )
        });

        tmp_files_created.insert(new_name.into());
        tmp_files_created.insert(reference_copy_name.into());

        TestOutcome::Failed(format!("SSIM {:.3}", comparison.ssim))
    }
}

struct TestResult {
    ref_file_name: String,
    outcome: TestOutcome,
    /// Time spent in `runtime.render()` for this frame (only measured in benchmark mode).
    render_duration: Option<Duration>,
}

enum TestOutcome {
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
