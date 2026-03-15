use crate::apply_variables::apply_variable_overrides;
use crate::image_comparison::compare_pixels;
use crate::test_config_json::{TestCase, load_test_cases};
use colored::Colorize;
use compiler::compile_isf::compile_isf;
use runtime::Runtime;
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

#[derive(Default)]
pub struct TestResult {
    pub test_name: String,
    pub test_case_index: Option<usize>,
    pub frame: Option<u32>,
    pub outcome: TestOutcome,
    /// Time spent in `runtime.render()` for this frame (only measured in benchmark mode).
    pub render_duration: Option<Duration>,
}

#[derive(Default)]
pub enum TestOutcome {
    #[default]
    Passed,
    Failed(String),
    AnErrorOccurred(String),
    ReferenceCreated,
}

pub struct TestsSummary {
    pub passed: u32,
    pub failed: u32,
    pub errors: u32,
    pub references_created: u32,
}

impl TestsSummary {
    fn new() -> Self {
        Self {
            passed: 0,
            failed: 0,
            errors: 0,
            references_created: 0,
        }
    }

    fn record(&mut self, result: &TestResult) {
        match &result.outcome {
            TestOutcome::Passed => self.passed += 1,
            TestOutcome::Failed(_) => self.failed += 1,
            TestOutcome::AnErrorOccurred(_) => self.errors += 1,
            TestOutcome::ReferenceCreated => self.references_created += 1,
        }
    }
}

/// Discover and filter ISF test files in the given directory.
/// The "failing" folder holds tests that are known to fail (e.g. unsupported features,
/// driver bugs) — they are skipped unless the filters explicitly target them.
pub fn discover_isf_files(
    res_dir: &Path,
    folder_filters: &[String],
    file_filters: &[String],
) -> Vec<PathBuf> {
    let all_files: Vec<PathBuf> = walkdir::WalkDir::new(res_dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "fs"))
        .map(|entry| entry.into_path())
        .collect();

    let mut stems: std::collections::HashMap<String, Vec<PathBuf>> =
        std::collections::HashMap::new();
    for file in &all_files {
        if let Some(stem) = file.file_stem().and_then(|s| s.to_str()) {
            stems.entry(stem.to_owned()).or_default().push(file.clone());
        }
    }

    // Collect all relative directory paths (from res_dir) that contain test files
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

    // Validate that requested folders and files match at least one entry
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
        if !stems.keys().any(|stem| matches_wildcard(file, stem)) {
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

    // Filter
    let mut files: Vec<PathBuf> = all_files
        .into_iter()
        .filter(|path| {
            // Apply folder filter
            if !folder_filters.is_empty()
                && !folder_filters.iter().any(|folder| {
                    let normalized = folder.replace('\\', "/");
                    path.parent()
                        .and_then(|parent| parent.strip_prefix(res_dir).ok())
                        .and_then(|relative| relative.to_str())
                        .map(|dir| dir.replace('\\', "/"))
                        .is_some_and(|dir| folder_matches(&normalized, &dir))
                })
            {
                return false;
            }

            // Apply file name filter
            if !file_filters.is_empty()
                && !file_filters.iter().any(|filter| {
                    path.file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|stem| matches_wildcard(filter, stem))
                })
            {
                return false;
            }

            // Skip failing tests unless filters explicitly match them
            let has_filters = !folder_filters.is_empty() || !file_filters.is_empty();
            if path.starts_with(res_dir.join("failing")) && !has_filters {
                return false;
            }

            true
        })
        .collect();

    files.sort();

    // Warn about duplicate stems: check filtered files against *all* files
    for file in &files {
        if let Some(stem) = file.file_stem().and_then(|s| s.to_str()) {
            if let Some(paths) = stems.get(stem) {
                if paths.len() > 1 {
                    eprintln!(
                        "ERROR: Multiple test files with stem '{stem}', please rename them:"
                    );
                    for path in paths {
                        eprintln!("  {}", path.display());
                    }
                    std::process::exit(1);
                }
            }
        }
    }

    // Warn about file names that are not snake_case (applied only on filtered files, so that it's not too annoying when you have added a bunch of files you have not formatted yet, but just once to run one specific file for now)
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

    files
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

pub fn run_all_tests(
    isf_files: &[PathBuf],
    reference_dir: &Path,
    tmp_dir: &Path,
    reference_mode: ReferenceMode,
    verbose: bool,
    benchmark: bool,
) -> TestsSummary {
    let mut summary = TestsSummary::new();
    let mut all_results: Vec<TestResult> = Vec::new();
    let mut runtime = Runtime::new_headless();

    for isf_path in isf_files {
        let results = run_isf_tests(
            &mut runtime,
            isf_path,
            reference_dir,
            tmp_dir,
            reference_mode,
            verbose,
            benchmark,
        );

        for result in &results {
            summary.record(result);
            print_result(result, verbose);
        }
        all_results.extend(results);
    }

    if benchmark {
        print_benchmark_results(&all_results);
    }

    summary
}

fn print_result(result: &TestResult, verbose: bool) {
    let name = format_test_result_name(result).bold();
    match &result.outcome {
        TestOutcome::Passed => {
            if verbose {
                println!("  {}: {name}", "SUCCESS".green());
            }
        }
        TestOutcome::Failed(msg) => {
            println!("  {}: {name}: {msg}", "FAILURE".red());
        }
        TestOutcome::AnErrorOccurred(msg) => {
            println!("  {}: {name}: {msg}", "ERROR".red());
        }
        TestOutcome::ReferenceCreated => {}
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
    benchmarked.sort_by(|a, b| b.1.cmp(&a.1));

    println!("Benchmark results (slowest first):");
    let mut total = Duration::ZERO;
    for (name, duration) in &benchmarked {
        println!("  {:>8.2}ms  {name}", duration.as_secs_f64() * 1000.0);
        total += *duration;
    }
    println!("  Total render time: {:.2}s", total.as_secs_f64());
}

/// Run all tests for a single ISF file.
fn run_isf_tests(
    runtime: &mut Runtime,
    isf_path: &Path,
    reference_dir: &Path,
    tmp_dir: &Path,
    reference_mode: ReferenceMode,
    verbose: bool,
    benchmark: bool,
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
                outcome: TestOutcome::AnErrorOccurred(format!("Failed to read ISF file: {e}")),
                ..Default::default()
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
                outcome: TestOutcome::AnErrorOccurred(format!("Failed to load test config: {e}")),
                ..Default::default()
            });
            return results;
        }
    };

    // Compile the ISF file once for all test cases

    // Collect variables during compilation.
    // RefCell needed because compile_isf takes Fn (not FnMut).
    let collected_variables = std::cell::RefCell::new(Vec::<(String, Variable)>::new());
    let fallback_image = isf_folder
        .join("../test_image.png")
        .canonicalize()
        .expect("test_image.png should exist in test-files/isf/");
    let compilation_result = compile_isf(
        Some(isf_folder),
        &isf_content,
        &format!("{isf_stem}.fs"),
        None, /* =vertex_shader_code, will be loaded automatically by compile_isf */
        &fallback_image,
        |id, variable| {
            collected_variables.borrow_mut().push((id, variable));
        },
    );
    let collected_variables = collected_variables.into_inner();

    let (graph_desc, output_node_id) = match compilation_result {
        Ok(result) => result,
        Err(e) => {
            results.push(TestResult {
                test_name: isf_stem.to_owned(),
                outcome: TestOutcome::AnErrorOccurred(format!("Compilation failed: {e}")),
                ..Default::default()
            });
            return results;
        }
    };

    // In UpdateAll mode, delete old references for this test so stale images from
    // removed test cases don't linger.
    if reference_mode == ReferenceMode::UpdateAll && reference_dir.exists() {
        let prefix = format!("{isf_stem}_t");
        if let Ok(entries) = std::fs::read_dir(reference_dir) {
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with(&prefix))
                {
                    std::fs::remove_file(entry.path()).unwrap_or_else(|e| {
                        panic!(
                            "Failed to delete old reference file '{}':\n{e}",
                            entry.path().display()
                        )
                    });
                }
            }
        }
    }

    // In Compare mode, check for stale reference images that don't match any current test case/frame.
    if reference_mode == ReferenceMode::Compare {
        if let Some(stale) = find_stale_references(isf_stem, &test_cases, reference_dir) {
            results.push(TestResult {
                test_name: isf_stem.to_owned(),
                outcome: TestOutcome::AnErrorOccurred(format!(
                    "Stale reference images found (test cases may have changed). Run with --update-refs to fix. Stale files: {}",
                    stale.join(", ")
                )),
                ..Default::default()
            });
            return results;
        }
    }

    for (case_index, test_case) in test_cases.iter().enumerate() {
        let case_results = run_single_test_case(
            runtime,
            isf_stem,
            &collected_variables,
            &graph_desc,
            output_node_id.clone(),
            reference_dir,
            tmp_dir,
            case_index,
            test_case,
            reference_mode,
            verbose,
            benchmark,
        );
        results.extend(case_results);
    }

    results
}

fn run_single_test_case(
    runtime: &mut Runtime,
    isf_stem: &str,
    collected_variables: &[(String, Variable)],
    graph_desc: &runtime_desc::prelude::RuntimeGraphDesc,
    output_node_id: runtime_desc::prelude::RuntimeNodeId,
    reference_dir: &Path,
    tmp_dir: &Path,
    test_case_index: usize,
    test_case: &TestCase,
    reference_mode: ReferenceMode,
    verbose: bool,
    benchmark: bool,
) -> Vec<TestResult> {
    let mut results = Vec::new();
    let test_name = isf_stem.to_owned();

    // Reset the runtime, preserving the expensive wgpu context.
    // In benchmark mode, reset GPU caches so each test starts fair.
    runtime.reset(benchmark /* reset_gpu_caches */);

    // Set the runtime graph (must be done after reset to regenerate resources)
    if let Err(e) = runtime.set_runtime_graph(graph_desc, output_node_id) {
        results.push(TestResult {
            test_name,
            test_case_index: Some(test_case_index),
            outcome: TestOutcome::AnErrorOccurred(format!("Failed to set runtime graph: {e}")),
            ..Default::default()
        });
        return results;
    }

    // Set up global Coollab variables (time, time_is_paused)
    runtime.blackboard_mut().set(
        "/Coollab/time".to_owned(),
        Variable {
            name: "Time".to_owned(),
            content: Box::new(Float {
                data: FloatData(0.0),
                metadata: FloatMetadata::default(),
            }),
            version: 0,
        },
    );
    runtime.blackboard_mut().set(
        "/Coollab/time_is_paused".to_owned(),
        Variable {
            name: "Time is Paused".to_owned(),
            content: Box::new(Bool {
                data: BoolData(0), // Not paused — advance_one_frame() needs this to increment time and frame_index
                metadata: BoolMetadata {
                    default: false,
                    identity: None,
                },
            }),
            version: 0,
        },
    );
    // Fixed date for deterministic tests
    runtime.blackboard_mut().set(
        "/Coollab/date".to_owned(),
        Variable {
            name: "Date".to_owned(),
            content: Box::new(Vec4 {
                data: Vec4Data::new(2026.0, 1.0, 15.0, 43200.0 /* noon (12 * 3600) */),
                metadata: Vec4Metadata::default(),
            }),
            version: 0,
        },
    );

    // Apply variables collected during compilation
    for (id, variable) in collected_variables {
        runtime.blackboard_mut().set(id.clone(), variable.clone());
    }

    // Apply variable overrides from test config
    if !test_case.variables.is_empty()
        && let Err(e) = apply_variable_overrides(runtime.blackboard_mut(), &test_case.variables)
    {
        results.push(TestResult {
            test_name,
            test_case_index: Some(test_case_index),
            outcome: TestOutcome::AnErrorOccurred(format!(
                "Failed to apply variable overrides: {e}"
            )),
            ..Default::default()
        });
        return results;
    }

    let render_size = ImageSize {
        width: test_case.width,
        height: test_case.height,
    };

    // Sort frames so we can render them in order, only advancing forward
    let mut sorted_frames = test_case.frames.clone();
    sorted_frames.sort();

    let mut current_frame: u32 = 0;

    for &target_frame in &sorted_frames {
        let reference_image_name = format!("{isf_stem}_t{test_case_index}_f{target_frame}.png");
        let reference_path = reference_dir.join(&reference_image_name);

        // In CreateMissing mode, skip frames that already have a reference image
        if reference_mode == ReferenceMode::CreateMissing && reference_path.exists() {
            continue;
        }

        // Advance to the target frame by rendering intermediate frames
        while current_frame < target_frame {
            if let Err(e) = runtime.render(render_size) {
                results.push(TestResult {
                    test_name,
                    test_case_index: Some(test_case_index),
                    frame: Some(target_frame),
                    outcome: TestOutcome::AnErrorOccurred(format!(
                        "Failed to render intermediate frame {current_frame}: {e}"
                    )),
                    ..Default::default()
                });
                return results;
            }
            runtime.advance_one_frame();
            current_frame += 1;
        }

        // Render the target frame
        let start = if benchmark {
            Some(Instant::now())
        } else {
            None
        };
        let image_data = match runtime.render(render_size) {
            Ok(data) => data,
            Err(e) => {
                results.push(TestResult {
                    test_name,
                    test_case_index: Some(test_case_index),
                    frame: Some(target_frame),
                    outcome: TestOutcome::AnErrorOccurred(format!("Failed to render: {e}")),
                    ..Default::default()
                });
                return results;
            }
        };
        let render_duration = start.map(|s| s.elapsed());

        let cpu_image = match runtime.to_cpu_image_rgba8(&image_data) {
            Ok(image) => image,
            Err(e) => {
                results.push(TestResult {
                    test_name,
                    test_case_index: Some(test_case_index),
                    frame: Some(target_frame),
                    outcome: TestOutcome::AnErrorOccurred(format!("Failed to get cpu data: {e}")),
                    ..Default::default()
                });
                return results;
            }
        };

        if reference_mode == ReferenceMode::Compare {
            let outcome = compare_with_reference(
                &cpu_image,
                &reference_path,
                test_case.width,
                test_case.height,
                tmp_dir,
                isf_stem,
                test_case_index,
                target_frame,
            );
            results.push(TestResult {
                test_name: test_name.clone(),
                test_case_index: Some(test_case_index),
                frame: Some(target_frame),
                outcome,
                render_duration,
            });
        } else {
            // Update references
            save_reference(&cpu_image, reference_dir, &reference_path, verbose);
            results.push(TestResult {
                test_name: test_name.clone(),
                test_case_index: Some(test_case_index),
                frame: Some(target_frame),
                outcome: TestOutcome::ReferenceCreated,
                render_duration,
            });
        }

        // Advance past this frame for the next iteration
        runtime.advance_one_frame();
        current_frame = target_frame + 1;
    }

    results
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
    width: u32,
    height: u32,
    tmp_dir: &Path,
    isf_stem: &str,
    test_case_index: usize,
    target_frame: u32,
) -> TestOutcome {
    let reference_image = match image::open(reference_path) {
        Ok(img) => img,
        Err(e) => {
            return TestOutcome::AnErrorOccurred(format!(
                "Failed to load reference image '{}': {e}. Run with --update-refs to generate it.",
                reference_path.display()
            ));
        }
    };
    let reference_pixels = reference_image.to_rgba8();

    let comparison = compare_pixels(cpu_image.as_raw(), reference_pixels.as_raw(), width, height);

    if comparison.passed {
        TestOutcome::Passed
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

        TestOutcome::Failed(format!(
            "{comparison}. Images saved to {}",
            tmp_dir.display()
        ))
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
