use crate::apply_variables::apply_variable_overrides;
use crate::image_comparison::{ComparisonTolerance, compare_images};
use crate::test_config_json::{TestCase, load_test_cases};
use colored::Colorize;
use compiler::compile_isf::compile_isf;
use compiler::link::{finalize_for_runtime, resolve_input_pins_in_module_graph};
use indicatif::{ProgressBar, ProgressStyle};
use runtime::Runtime;
use runtime_desc::prelude::{RtnLoadImageDesc, RuntimeNodeDesc, RuntimeNodeIndex};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use utils::ImageSize;
use variables::prelude::*;

#[derive(Clone, Copy, PartialEq)]
pub enum ReferenceMode {
    /// Run tests and compare against existing references. Error if a reference is missing.
    Compare,
    /// Overwrite all reference images with current output.
    UpdateAll,
    /// Only process tests whose reference images are missing. Skip tests that already have references.
    CreateMissing,
}

pub struct TestResult {
    pub test_name: String,
    pub test_case_index: Option<usize>,
    pub frame: Option<u32>,
    pub outcome: TestOutcome,
    /// Time spent in `runtime.render()` for this frame (only measured in benchmark mode).
    pub render_duration: Option<Duration>,
}

pub enum TestOutcome {
    /// Comparison ran and met the SSIM threshold.
    Passed { ssim: f64 },
    /// Either an SSIM mismatch or any other failure (render/IO/compile error message).
    Failed(String),
    MissingReference,
    ReferenceCreated,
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
    pub reference_mode: ReferenceMode,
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
        }
    }
}

/// Discover and filter ISF test files in the given directory.
/// The "failing" folder holds tests that are known to fail (e.g. unsupported features,
/// driver bugs) - they are skipped unless the filters explicitly target them.
/// `ignore_folders` and `ignore_files` let the caller drop specific folders or files by
/// pattern (e.g. CI excludes raymarchers that drift on lavapipe).
#[allow(clippy::too_many_arguments)] // Independent filter sets
pub fn discover_isf_files(
    res_dir: &Path,
    folder_filters: &[String],
    file_filters: &[String],
    ignore_folders: &[String],
    ignore_files: &[String],
) -> Vec<PathBuf> {
    let all_files = collect_isf_files(res_dir);
    let stems_by_name = group_files_by_stem(&all_files);

    validate_filters_or_exit(
        res_dir,
        &all_files,
        &stems_by_name,
        folder_filters,
        file_filters,
    );

    let mut files = filter_isf_files(
        res_dir,
        all_files,
        folder_filters,
        file_filters,
        ignore_folders,
        ignore_files,
    );
    files.sort();

    enforce_unique_stems_or_exit(&files, &stems_by_name);
    enforce_snake_case_filenames_or_exit(&files);

    files
}

fn collect_isf_files(res_dir: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(res_dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "fs"))
        .map(|entry| entry.into_path())
        .collect()
}

fn group_files_by_stem(files: &[PathBuf]) -> std::collections::HashMap<String, Vec<PathBuf>> {
    let mut stems: std::collections::HashMap<String, Vec<PathBuf>> =
        std::collections::HashMap::new();
    for file in files {
        if let Some(stem) = file.file_stem().and_then(|s| s.to_str()) {
            stems.entry(stem.to_owned()).or_default().push(file.clone());
        }
    }
    stems
}

fn validate_filters_or_exit(
    res_dir: &Path,
    all_files: &[PathBuf],
    stems_by_name: &std::collections::HashMap<String, Vec<PathBuf>>,
    folder_filters: &[String],
    file_filters: &[String],
) {
    let all_relative_dirs: Vec<String> = all_files
        .iter()
        .filter_map(|path| {
            path.parent()?
                .strip_prefix(res_dir)
                .ok()?
                .to_str()
                .map(|s| s.replace('\\', "/"))
        })
        .collect();

    let mut has_errors = false;
    for folder in folder_filters {
        let normalized = folder.replace('\\', "/");
        if !all_relative_dirs
            .iter()
            .any(|dir| folder_matches(&normalized, dir))
        {
            eprintln!(
                "ERROR: Requested folder '{folder}' does not match any folder in {}",
                res_dir.display()
            );
            has_errors = true;
        }
    }
    for file in file_filters {
        if !stems_by_name
            .keys()
            .any(|stem| matches_wildcard(file, stem))
        {
            eprintln!(
                "ERROR: Requested file '{file}' does not match any test file in {}",
                res_dir.display()
            );
            has_errors = true;
        }
    }
    if has_errors {
        std::process::exit(1);
    }
}

#[allow(clippy::too_many_arguments)] // Independent filter sets
fn filter_isf_files(
    res_dir: &Path,
    all_files: Vec<PathBuf>,
    folder_filters: &[String],
    file_filters: &[String],
    ignore_folders: &[String],
    ignore_files: &[String],
) -> Vec<PathBuf> {
    all_files
        .into_iter()
        .filter(|path| {
            let relative_dir = path
                .parent()
                .and_then(|parent| parent.strip_prefix(res_dir).ok())
                .and_then(|relative| relative.to_str())
                .map(|dir| dir.replace('\\', "/"));

            if !folder_filters.is_empty()
                && !folder_filters.iter().any(|folder| {
                    let normalized = folder.replace('\\', "/");
                    relative_dir
                        .as_deref()
                        .is_some_and(|dir| folder_matches(&normalized, dir))
                })
            {
                return false;
            }

            if !file_filters.is_empty()
                && !file_filters.iter().any(|filter| {
                    path.file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|stem| matches_wildcard(filter, stem))
                })
            {
                return false;
            }

            if !ignore_folders.is_empty()
                && ignore_folders.iter().any(|folder| {
                    let normalized = folder.replace('\\', "/");
                    relative_dir
                        .as_deref()
                        .is_some_and(|dir| folder_matches(&normalized, dir))
                })
            {
                return false;
            }

            if !ignore_files.is_empty()
                && path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|stem| {
                        ignore_files.iter().any(|skip| matches_wildcard(skip, stem))
                    })
            {
                return false;
            }

            // Skip the "failing" folder unless filters explicitly target something inside it.
            let has_filters = !folder_filters.is_empty() || !file_filters.is_empty();
            if path.starts_with(res_dir.join("failing")) && !has_filters {
                return false;
            }

            true
        })
        .collect()
}

fn enforce_unique_stems_or_exit(
    files: &[PathBuf],
    stems_by_name: &std::collections::HashMap<String, Vec<PathBuf>>,
) {
    for file in files {
        if let Some(stem) = file.file_stem().and_then(|s| s.to_str())
            && let Some(paths) = stems_by_name.get(stem)
            && paths.len() > 1
        {
            eprintln!("ERROR: Multiple test files with stem '{stem}', please rename them:");
            for path in paths {
                eprintln!("  {}", path.display());
            }
            std::process::exit(1);
        }
    }
}

/// Run only on filtered files: when adding several unformatted files at once but running just one
/// for now, we don't want every other unformatted file blocking the test run.
fn enforce_snake_case_filenames_or_exit(files: &[PathBuf]) {
    let non_snake_case_files: Vec<&Path> = files
        .iter()
        .filter(|path| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|stem| !is_snake_case(stem))
        })
        .map(|p| p.as_path())
        .collect();
    if !non_snake_case_files.is_empty() {
        eprintln!(
            "{}: Test file names must be snake_case. Just for the sake of consistency.",
            "ERROR".red()
        );
        eprintln!("The following files need to be renamed:");
        for path in &non_snake_case_files {
            eprintln!("  {}", path.display());
        }
        std::process::exit(1);
    }
}

/// Checks if a file's relative directory starts with the given folder filter.
/// Both the filter and dir should use `/` as separator.
/// The filter supports `*` wildcards on each path component.
/// E.g. filter `isf/atom*` matches dir `isf/atomic` and `isf/atomic/sub`.
fn folder_matches(filter: &str, dir: &str) -> bool {
    let filter_parts: Vec<&str> = filter.split('/').collect();
    let dir_parts: Vec<&str> = dir.split('/').collect();
    if filter_parts.len() > dir_parts.len() {
        return false;
    }
    filter_parts
        .iter()
        .zip(dir_parts.iter())
        .all(|(pattern, actual)| matches_wildcard(pattern, actual))
}

/// Matches `text` against a `pattern` that may contain `*` wildcards.
/// Each `*` matches any sequence of characters (including empty).
fn matches_wildcard(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return text == pattern; // No wildcard, exact match
    }

    let mut remaining = text;

    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            // First segment must match at the start
            if !remaining.starts_with(part) {
                return false;
            }
            remaining = &remaining[part.len()..];
        } else if i == parts.len() - 1 {
            // Last segment must match at the end
            if !remaining.ends_with(part) {
                return false;
            }
            remaining = &remaining[..remaining.len() - part.len()];
        } else {
            // Middle segments must appear in order
            match remaining.find(part) {
                Some(pos) => remaining = &remaining[pos + part.len()..],
                None => return false,
            }
        }
    }

    true
}

fn is_snake_case(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    if s.starts_with('_') || s.ends_with('_') {
        return false;
    }
    if s.contains("__") {
        return false;
    }
    s.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

pub fn run_all_tests(isf_files: &[PathBuf], config: &TestRunConfig) -> TestsSummary {
    let mut summary = TestsSummary::default();
    let mut all_results: Vec<TestResult> = Vec::new();
    let mut runtime = Runtime::new_headless();

    // Progress bar only makes sense for a TTY (local dev). In CI / piped output
    // its ANSI cursor-clear escapes can wipe the failure lines we print in
    // between bar redraws, hiding the per-test SSIM scores from the CI log.
    // None when not a TTY: callers use plain println instead.
    let progress_bar: Option<ProgressBar> = std::io::stderr()
        .is_terminal()
        .then(|| make_progress_bar(isf_files.len() as u64));

    for (file_index, isf_path) in isf_files.iter().enumerate() {
        let display_name = isf_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "<unknown>".to_owned());
        if let Some(progress_bar) = &progress_bar {
            progress_bar.set_position(file_index as u64 + 1);
            progress_bar.set_message(display_name);
        }

        let results = run_isf_tests(&mut runtime, isf_path, config);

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
    let name = format_test_result_name(result).bold();
    match &result.outcome {
        TestOutcome::Passed { ssim } => {
            verbose.then(|| format!("  {}: {name} (SSIM {ssim:.3})", "SUCCESS".green()))
        }
        TestOutcome::Failed(message) => Some(format!("  {}: {name}: {message}", "FAILURE".red())),
        TestOutcome::MissingReference => Some(format!(
            "  {}: {name}: run with --update-refs to generate it",
            "MISSING REFERENCE".yellow()
        )),
        TestOutcome::ReferenceCreated => None,
    }
}

fn format_test_result_name(result: &TestResult) -> String {
    let mut name = result.test_name.clone();
    if let Some(idx) = result.test_case_index {
        name.push_str(&format!(" test_{idx}"));
    }
    if let Some(frame) = result.frame {
        name.push_str(&format!(" frame_{frame}"));
    }
    name
}

fn print_benchmark_results(results: &[TestResult]) {
    let mut benchmarked: Vec<_> = results
        .iter()
        .filter_map(|r| {
            r.render_duration
                .map(|duration| (format_test_result_name(r), duration))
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

/// Run all tests for a single ISF file.
fn run_isf_tests(
    runtime: &mut Runtime,
    isf_path: &Path,
    config: &TestRunConfig,
) -> Vec<TestResult> {
    let mut results = Vec::new();

    let isf_stem = isf_path
        .file_stem()
        .and_then(|s| s.to_str())
        .expect("ISF file should have a valid UTF-8 stem");
    let isf_folder = isf_path.parent().unwrap_or(Path::new("."));

    // Load ISF content
    let isf_content = match std::fs::read_to_string(isf_path) {
        Ok(c) => c,
        Err(e) => {
            results.push(TestResult {
                test_name: isf_stem.to_owned(),
                test_case_index: None,
                frame: None,
                outcome: TestOutcome::Failed(format!("Failed to read ISF file: {e}")),
                render_duration: None,
            });
            return results;
        }
    };

    // Load test config
    let config_path = isf_folder.join(format!("{isf_stem}.json5"));
    let test_cases = match load_test_cases(&config_path) {
        Ok(c) => c,
        Err(e) => {
            results.push(TestResult {
                test_name: isf_stem.to_owned(),
                test_case_index: None,
                frame: None,
                outcome: TestOutcome::Failed(format!("Failed to load test config: {e}")),
                render_duration: None,
            });
            return results;
        }
    };

    // Compile the ISF file once for all test cases. Standalone tests have no
    // upstream layer, so every ISF image input (primary or auxiliary) is
    // wired to a shared default image so shaders that sample inputs render
    // meaningful content matching the official ISF preview website.
    let test_image_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("test-files/test_image.png");

    let graph_desc = match compile_isf(isf_folder, &isf_content, &format!("{isf_stem}.fs")) {
        Ok(mut module) => {
            // Wire every input pin to a single shared LoadImage node — every
            // pin gets the same test image, so one node + N references avoids
            // loading and caching the texture N times.
            let pin_count = module.graph.input_pins.len();
            let sources: Vec<Option<RuntimeNodeIndex>> = if pin_count == 0 {
                Vec::new()
            } else {
                let shared_load =
                    module
                        .graph
                        .add_node(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
                            label: Some("INPUT image (test default)".to_owned()),
                            path: test_image_path,
                            is_hot_reloaded: false,
                        }));
                vec![Some(shared_load); pin_count]
            };
            if let Err(e) = resolve_input_pins_in_module_graph(&mut module.graph, &sources) {
                results.push(TestResult {
                    test_name: isf_stem.to_owned(),
                    test_case_index: None,
                    frame: None,
                    outcome: TestOutcome::Failed(format!("Failed to wire input pins: {e}")),
                    render_duration: None,
                });
                return results;
            }
            finalize_for_runtime(module)
        }
        Err(e) => {
            results.push(TestResult {
                test_name: isf_stem.to_owned(),
                test_case_index: None,
                frame: None,
                outcome: TestOutcome::Failed(format!("Compilation failed: {e}")),
                render_duration: None,
            });
            return results;
        }
    };

    // In UpdateAll mode, wipe stale refs (so removed test cases don't linger)
    // and the tmp diffs (so the user's manual review queue isn't polluted by
    // diffs we're about to overwrite).
    if config.reference_mode == ReferenceMode::UpdateAll {
        let prefix = format!("{isf_stem}_t");
        remove_files_with_prefix(config.reference_dir, &prefix, |path, e| {
            panic!(
                "Failed to delete old reference file '{}':\n{e}",
                path.display()
            )
        });
        remove_files_with_prefix(config.tmp_dir, &prefix, |path, e| {
            eprintln!(
                "Warning: failed to delete tmp file '{}': {e}",
                path.display()
            )
        });
    }

    // In Compare mode, check for stale reference images that don't match any current test case/frame.
    if config.reference_mode == ReferenceMode::Compare
        && let Some(stale) = find_stale_references(isf_stem, &test_cases, config.reference_dir)
    {
        results.push(TestResult {
            test_name: isf_stem.to_owned(),
            test_case_index: None,
            frame: None,
            outcome: TestOutcome::Failed(format!(
                "Stale reference images found (test cases may have changed). Run with --update-refs to fix. Stale files: {}",
                stale.join(", ")
            )),
            render_duration: None,
        });
        return results;
    }

    for (case_index, test_case) in test_cases.iter().enumerate() {
        let case_results = run_single_test_case(
            runtime,
            isf_stem,
            &graph_desc,
            case_index,
            test_case,
            config,
        );
        results.extend(case_results);
    }

    results
}

fn run_single_test_case(
    runtime: &mut Runtime,
    isf_stem: &str,
    graph_desc: &runtime_desc::prelude::RuntimeGraphDesc,
    test_case_index: usize,
    test_case: &TestCase,
    config: &TestRunConfig,
) -> Vec<TestResult> {
    let mut results = Vec::new();
    let test_name = isf_stem.to_owned();

    let failed = |frame: Option<u32>, message: String| TestResult {
        test_name: test_name.clone(),
        test_case_index: Some(test_case_index),
        frame,
        outcome: TestOutcome::Failed(message),
        render_duration: None,
    };

    // Reset the runtime, preserving the expensive wgpu context.
    // In benchmark mode, reset GPU caches so each test starts fair.
    runtime.reset(config.benchmark /* reset_gpu_caches */);

    // Set the runtime graph (must be done after reset to regenerate resources)
    if let Err(e) = runtime.set_runtime_graph(graph_desc) {
        results.push(failed(None, format!("Failed to set runtime graph: {e}")));
        return results;
    }

    let mut blackboard = match build_test_blackboard(graph_desc, test_case) {
        Ok(b) => b,
        Err(e) => {
            results.push(failed(None, e));
            return results;
        }
    };

    let render_size = ImageSize {
        width: test_case.width,
        height: test_case.height,
    };

    // Sort frames so we can render them in order, only advancing forward.
    let mut sorted_frames = test_case.frames.clone();
    sorted_frames.sort();

    let mut current_frame: u32 = 0;

    for &target_frame in &sorted_frames {
        let reference_image_name = format!("{isf_stem}_t{test_case_index}_f{target_frame}.png");
        let primary_reference_path = config.reference_dir.join(&reference_image_name);
        let override_reference_path = config
            .reference_override_dir
            .map(|dir| dir.join(&reference_image_name));
        // Compare against the override if present, else the primary ref. Writes
        // always target the primary - the override is curated, not generated.
        let effective_reference_path = override_reference_path
            .as_ref()
            .filter(|path| path.exists())
            .unwrap_or(&primary_reference_path);

        if config.reference_mode == ReferenceMode::CreateMissing && primary_reference_path.exists()
        {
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

        let outcome = if config.reference_mode == ReferenceMode::Compare {
            compare_with_reference(
                &cpu_image,
                effective_reference_path,
                config.tmp_dir,
                isf_stem,
                test_case_index,
                target_frame,
                config.tolerance,
            )
        } else {
            save_reference(
                &cpu_image,
                config.reference_dir,
                &primary_reference_path,
                config.verbose,
            );
            TestOutcome::ReferenceCreated
        };

        results.push(TestResult {
            test_name: test_name.clone(),
            test_case_index: Some(test_case_index),
            frame: Some(target_frame),
            outcome,
            render_duration,
        });

        current_frame = target_frame + 1;
    }

    results
}

/// Build the per-test Blackboard: register variables, lock Date/Time to deterministic values,
/// and apply per-test variable overrides. Errors come back as a user-facing message.
fn build_test_blackboard(
    graph_desc: &runtime_desc::prelude::RuntimeGraphDesc,
    test_case: &TestCase,
) -> std::result::Result<Blackboard, String> {
    let mut blackboard = Blackboard::default();

    for (id, desc) in &graph_desc.variables {
        blackboard.register(id.clone(), desc.clone());
    }
    blackboard.for_each_mut(&mut |_, named_variable| {
        match &mut named_variable.variable {
            Variable::Date(data, metadata) => {
                *data = DateData(glam::Vec4::new(
                    2026.0, 1.0, 15.0, 43200.0, /* noon (12 * 3600) */
                ));
                metadata.auto_update = false;
            }
            Variable::Time(_, metadata) => {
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
) -> std::result::Result<(image::RgbaImage, Option<Duration>), String> {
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

fn compare_with_reference(
    cpu_image: &image::RgbaImage,
    reference_path: &Path,
    tmp_dir: &Path,
    isf_stem: &str,
    test_case_index: usize,
    target_frame: u32,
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
        let prefix = format!("{isf_stem}_t{test_case_index}_f{target_frame}");
        let new_path = tmp_dir.join(format!("{prefix}_new.png"));
        let reference_copy_path = tmp_dir.join(format!("{prefix}_reference.png"));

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

fn remove_files_with_prefix(dir: &Path, prefix: &str, on_error: impl Fn(&Path, std::io::Error)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(prefix))
            && let Err(e) = std::fs::remove_file(entry.path())
        {
            on_error(&entry.path(), e);
        }
    }
}

/// Returns the list of stale reference image filenames for this ISF file, if any.
fn find_stale_references(
    isf_stem: &str,
    test_cases: &[TestCase],
    reference_dir: &Path,
) -> Option<Vec<String>> {
    if !reference_dir.exists() {
        return None;
    }

    let expected: std::collections::HashSet<String> = test_cases
        .iter()
        .enumerate()
        .flat_map(|(case_index, test_case)| {
            test_case
                .frames
                .iter()
                .map(move |&frame| format!("{isf_stem}_t{case_index}_f{frame}.png"))
        })
        .collect();

    let prefix = format!("{isf_stem}_t");
    let entries = std::fs::read_dir(reference_dir).ok()?;
    let stale: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            if name.starts_with(&prefix) && !expected.contains(&name) {
                Some(name)
            } else {
                None
            }
        })
        .collect();

    if stale.is_empty() { None } else { Some(stale) }
}
