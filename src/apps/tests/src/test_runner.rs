use crate::Result;
use crate::apply_variables::apply_variable_overrides;
use crate::image_comparison::{ComparisonTolerance, compare_images};
use crate::test_config_json::TestCase;
use crate::test_isf::{build_isf_graph, collect_isf_files, isf_relative_dir, load_isf_test_cases};
use crate::test_runtime_graph::{RuntimeGraphTestSpec, all_runtime_graph_tests};
use colored::Colorize;
use indicatif::{ProgressBar, ProgressStyle};
use runtime::Runtime;
use runtime_desc::prelude::RuntimeGraphDesc;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use utils::{ImageSize, is_snake_case};
use variables::prelude::*;

/// One discovered test, ready to run. Both variants flow through the same
/// `run_test` -> `run_single_test_case` pipeline. ISF tests get their graph
/// from the compiler; runtime graph tests build it directly in Rust. Both
/// load their test cases at discovery time (eagerly from the sidecar JSON5
/// for ISF, or already on `RuntimeGraphTestSpec` for runtime graph).
pub enum Test {
    Isf {
        path: PathBuf,
        test_cases: Vec<TestCase>,
    },
    RuntimeGraph(RuntimeGraphTestSpec),
}

impl Test {
    /// File name as it appears in reference image filenames and CLI `--file` filters.
    pub fn file(&self) -> &str {
        match self {
            Test::Isf { path, .. } => path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("<unknown>"),
            Test::RuntimeGraph(spec) => spec.file,
        }
    }

    /// Folder for `--folder` / `--ignore-folder` matching, "/"-separated.
    /// Panics on a malformed ISF path (programming bug - `collect_isf_files`
    /// only returns descendants of the root).
    pub fn relative_dir(&self) -> String {
        match self {
            Test::Isf { path, .. } => isf_relative_dir(path),
            Test::RuntimeGraph(spec) => spec.folder.to_owned(),
        }
    }

    /// True if any segment of the test's `relative_dir` is `failing` -
    /// ISF tests under `test-isf/failing/`, runtime graph tests under
    /// `test_runtime_graph/failing/`, future Lua/Python tests with the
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
            Test::RuntimeGraph(spec) => &spec.test_cases,
        }
    }

    /// Test kind for the `--kind` filter. The two kinds share the same
    /// `folder` namespace (so `--folder failing` matches both); `--kind`
    /// is the orthogonal axis when you specifically want one kind only.
    pub fn kind(&self) -> Kind {
        match self {
            Test::Isf { .. } => Kind::Isf,
            Test::RuntimeGraph(_) => Kind::RuntimeGraph,
        }
    }
}

/// Test kind, the variant axis behind `--kind`. ISF tests live under
/// `test-isf/` and compile through the shader pipeline; RuntimeGraph tests
/// are Rust-defined builders under `test_runtime_graph/`. CLI accepts the
/// short forms (`isf`, `rtgraph`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Isf,
    RuntimeGraph,
}

impl Kind {
    /// Parse a `--kind` CLI argument. Returns an `Err` with a user-facing
    /// message when the value isn't recognised.
    pub fn from_arg(arg: &str) -> Result<Self> {
        match arg {
            "isf" => Ok(Kind::Isf),
            "rtgraph" => Ok(Kind::RuntimeGraph),
            other => Err(format!(
                "unknown test kind '{other}'. Use one of: 'isf', 'rtgraph'"
            )),
        }
    }
}

#[derive(Default)]
pub struct Filters {
    /// `--folder <PATTERN>`: include only tests whose `relative_dir` is
    /// matched by one of these (`*` wildcards allowed).
    pub folders: Vec<String>,
    /// `--file <PATTERN>`: include only tests whose file matches one of
    /// these (`*` wildcards allowed).
    pub files: Vec<String>,
    /// `--kind <isf|rtgraph>`: include only tests of one of these kinds.
    /// Orthogonal to `folders` (folders are kind-agnostic).
    pub kinds: Vec<Kind>,
    /// `--ignore-folder <PATTERN>`: exclude tests whose `relative_dir`
    /// matches one of these (same matching rules as `folders`,
    /// `*` wildcards allowed).
    pub ignore_folders: Vec<String>,
    /// `--ignore-file <PATTERN>`: exclude tests whose file matches one of
    /// these (`*` wildcards allowed).
    pub ignore_files: Vec<String>,
}

impl Filters {
    /// True if `test` passes every filter.
    pub fn keep(&self, test: &Test) -> bool {
        let relative_dir = test.relative_dir();
        let file = test.file();

        if !self.folders.is_empty()
            && !self.folders.iter().any(|folder| {
                let normalized = folder.replace('\\', "/");
                folder_matches(&normalized, &relative_dir)
            })
        {
            return false;
        }

        if !self.files.is_empty()
            && !self
                .files
                .iter()
                .any(|filter| matches_wildcard(filter, file))
        {
            return false;
        }

        if !self.kinds.is_empty() && !self.kinds.contains(&test.kind()) {
            return false;
        }

        if !self.ignore_folders.is_empty()
            && self.ignore_folders.iter().any(|folder| {
                let normalized = folder.replace('\\', "/");
                folder_matches(&normalized, &relative_dir)
            })
        {
            return false;
        }

        if !self.ignore_files.is_empty()
            && self
                .ignore_files
                .iter()
                .any(|skip| matches_wildcard(skip, file))
        {
            return false;
        }

        // Skip the "failing" folder unless filters explicitly target something
        // inside it. `--folder` and `--file` unlock failing tests (the user
        // asked for a specific path or file); `--kind` does NOT unlock (you
        // can ask for "all rtgraph tests" without that meaning "include the
        // broken ones").
        let has_failing_unlock = !self.folders.is_empty() || !self.files.is_empty();
        if test.is_in_failing_folder() && !has_failing_unlock {
            return false;
        }

        true
    }

    pub fn errors_for_filters_not_corresponding_to_an_actual_file_or_folder(
        &self,
        all_tests: &[Test],
    ) -> Vec<String> {
        let all_dirs: Vec<String> = all_tests.iter().map(|test| test.relative_dir()).collect();
        let mut errors = Vec::new();
        let folder_does_not_match = |pattern: &str| {
            let normalized = pattern.replace('\\', "/");
            !all_dirs.iter().any(|dir| folder_matches(&normalized, dir))
        };
        let file_does_not_match = |pattern: &str| {
            !all_tests
                .iter()
                .any(|test| matches_wildcard(pattern, test.file()))
        };
        for folder in &self.folders {
            if folder_does_not_match(folder) {
                errors.push(format!(
                    "--folder '{folder}' does not match any ISF folder under test-isf/ or any runtime graph folder in src/test_runtime_graph"
                ));
            }
        }
        for folder in &self.ignore_folders {
            if folder_does_not_match(folder) {
                errors.push(format!(
                    "--ignore-folder '{folder}' does not match any ISF folder under test-isf/ or any runtime graph folder in src/test_runtime_graph"
                ));
            }
        }
        for filter in &self.files {
            if file_does_not_match(filter) {
                errors.push(format!(
                    "--file '{filter}' does not match any file (.fs under test-isf/ or .rs in src/test_runtime_graph)"
                ));
            }
        }
        for filter in &self.ignore_files {
            if file_does_not_match(filter) {
                errors.push(format!(
                    "--ignore-file '{filter}' does not match any file (.fs under test-isf/ or .rs in src/test_runtime_graph)"
                ));
            }
        }
        errors
    }
}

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
    /// Same string used as the reference image stem (see `reference_stem`):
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

/// Discover and filter all tests: ISF `.fs` files under the ISF root plus
/// the registered runtime graph specs in test_runtime_graph. The "failing" folder holds tests that
/// are known to fail (e.g. unsupported features, driver bugs) - they are
/// skipped unless `filters.folders` / `filters.files` explicitly target them.
/// `filters.ignore_folders` / `filters.ignore_files` let the caller drop
/// specific folders or tests by pattern, useful for skipping tests that are
/// known broken on the current machine.
pub fn discover_tests(filters: &Filters) -> Vec<Test> {
    let mut all_tests: Vec<Test> = collect_isf_files()
        .into_iter()
        .map(|path| {
            // Load ISF test cases at discovery so a malformed sidecar surfaces
            // before any test runs, matching RuntimeGraphTestSpec's behaviour.
            let test_cases = load_isf_test_cases(&path).unwrap_or_else(|e| {
                panic!(
                    "Failed to load ISF test config for '{}': {e}",
                    path.display()
                )
            });
            Test::Isf { path, test_cases }
        })
        .chain(
            all_runtime_graph_tests()
                .into_iter()
                .map(Test::RuntimeGraph),
        )
        .collect();

    let filter_errors =
        filters.errors_for_filters_not_corresponding_to_an_actual_file_or_folder(&all_tests);
    if !filter_errors.is_empty() {
        for error in &filter_errors {
            eprintln!("ERROR: {error}");
        }
        std::process::exit(1);
    }

    // Uniqueness must be checked on the pre-filter set: a duplicate file in
    // `failing/` or one excluded by `--ignore-file` is still a real conflict.
    // It would otherwise only surface the next time someone runs with
    // different filters, by which point two tests are silently overwriting
    // each other's reference image.
    enforce_unique_files_or_exit(&all_tests);

    all_tests.retain(|test| filters.keep(test));
    all_tests.sort_by(|a, b| a.file().cmp(b.file()));

    // Run only on filtered tests: when adding several with non-snake_case files
    // at once but running just one for now, we don't want every other unformatted
    // file blocking the test run.
    enforce_snake_case_files_or_exit(&all_tests);

    all_tests
}

fn enforce_unique_files_or_exit(tests: &[Test]) {
    let mut by_file: std::collections::HashMap<&str, Vec<&Test>> = std::collections::HashMap::new();
    for test in tests {
        by_file.entry(test.file()).or_default().push(test);
    }
    let mut has_errors = false;
    for (file, dupes) in &by_file {
        if dupes.len() > 1 {
            eprintln!("ERROR: Multiple tests with file name '{file}', please rename:");
            for test in dupes {
                match test {
                    Test::Isf { path, .. } => eprintln!("  ISF file: {}", path.display()),
                    Test::RuntimeGraph(spec) => {
                        eprintln!("  graph test (folder '{}')", spec.folder)
                    }
                }
            }
            has_errors = true;
        }
    }
    if has_errors {
        std::process::exit(1);
    }
}

fn enforce_snake_case_files_or_exit(tests: &[Test]) {
    let bad: Vec<&Test> = tests
        .iter()
        .filter(|test| !is_snake_case(test.file()))
        .collect();
    if !bad.is_empty() {
        eprintln!(
            "{}: Test files must be snake_case. Just for the sake of consistency, and also - is forbidden because it is used to delimitate `test name` from `test case name` and from `frame index`.",
            "ERROR".red()
        );
        for test in &bad {
            match test {
                Test::Isf { path, .. } => eprintln!("  ISF file: {}", path.display()),
                Test::RuntimeGraph(spec) => {
                    eprintln!("  graph test '{}' (folder '{}')", spec.file, spec.folder)
                }
            }
        }
        std::process::exit(1);
    }
}

/// Checks if a file's relative directory starts with the given folder filter.
/// Both the filter and dir should use `/` as separator.
/// The filter supports `*` wildcards on each path component.
/// E.g. filter `atom*` matches dir `atomic` and `atomic/sub`.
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
            "  {}: {name}: run with --update-refs to generate it",
            "MISSING REFERENCE".yellow()
        )),
        TestOutcome::ReferenceCreated => None,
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

/// Run all test cases for a single test.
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

    // For ISF, compile once and reuse the same graph for every case (cases
    // only differ by variable overrides at render time). For runtime graph
    // tests, the builder is parameterized by `&TestCase`, so the graph is
    // rebuilt per case - matching the ISF model where each case can swap
    // in different inputs.
    let prebuilt_isf_graph = match test {
        Test::Isf { path, .. } => match build_isf_graph(path) {
            Ok(graph) => Some(graph),
            Err(message) => return fail_early(message),
        },
        Test::RuntimeGraph(_) => None,
    };

    // In UpdateAll mode, wipe stale refs (so removed test cases don't linger)
    // and the tmp diffs (so the user's manual review queue isn't polluted by
    // diffs we're about to overwrite).
    if config.reference_mode == ReferenceMode::UpdateAll {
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
    if config.reference_mode == ReferenceMode::Compare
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
        let graph_desc = match (test, &prebuilt_isf_graph) {
            (Test::Isf { .. }, Some(graph)) => graph.clone(),
            (Test::RuntimeGraph(spec), _) => match (spec.build)(test_case) {
                Ok(graph) => graph,
                Err(e) => {
                    results.push(TestResult {
                        full_test_case_name: name_for_frame(None),
                        outcome: TestOutcome::Failed(format!(
                            "Graph builder '{}' failed: {e}",
                            spec.file
                        )),
                        render_duration: None,
                    });
                    continue;
                }
            },
            (Test::Isf { .. }, None) => {
                unreachable!("ISF graph is always prebuilt above when test is Isf")
            }
        };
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
    graph_desc: &RuntimeGraphDesc,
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
                &frame_name,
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
            full_test_case_name: frame_name,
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
) -> Result<Blackboard> {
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

/// Build the case-and-frame stem used everywhere a test needs a stable
/// identity for (test, case, frame). Format:
/// `{test_name}[-{case_id}][-frame{n}]` where:
///
/// - the `-{case_id}` segment is the case's name when set, else `case{idx}`,
///   and is OMITTED when the test has exactly one case AND that case is
///   unnamed (no need to disambiguate)
/// - the `-frame{n}` segment is OMITTED when the case's `frames` is just
///   `[0]` (the implicit single-frame default), or when `frame` is `None`
///   (used for failure results produced before any frame ran)
fn full_test_case_name(
    test_name: &str,
    test_case_index: usize,
    test_case: &TestCase,
    is_single_unnamed_case: bool,
    frame: Option<u32>,
) -> String {
    let mut stem = test_name.to_owned();
    if !is_single_unnamed_case {
        match &test_case.name {
            Some(name) => stem.push_str(&format!("-{name}")),
            None => stem.push_str(&format!("-case{test_case_index}")),
        }
    }
    if let Some(frame) = frame
        && test_case.frames.as_slice() != [0]
    {
        stem.push_str(&format!("-frame{frame}"));
    }
    stem
}

/// True iff `filename` is a reference image belonging to test `test_name`,
/// regardless of which case or frame it was generated for. Recognises the
/// `{test_name}.png` and `{test_name}-<case_id and/or frame>.png` forms
/// structurally, WITHOUT consulting the current test cases - so a ref left
/// behind by a removed or renamed case is still recognised as belonging to
/// this test, and thus reported as stale (or cleaned up in `--update-refs`).
fn is_reference_file_for_test(filename: &str, test_name: &str) -> bool {
    // Test names are snake_case (no `-`), so a leading `-` right after the prefix
    // is always our own case/frame separator, never a sibling test whose name
    // happens to share this prefix.
    let Some(rest) = filename.strip_prefix(test_name) else {
        return false;
    };
    // Bare `{test_name}.png` (single unnamed default case), or
    // `{test_name}-...png` carrying a case id and/or `-frame{n}` segment.
    rest == ".png"
        || rest
            .strip_prefix('-')
            .is_some_and(|after_dash| after_dash.ends_with(".png"))
}

fn remove_reference_files(dir: &Path, test_name: &str, on_error: impl Fn(&Path, std::io::Error)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| is_reference_file_for_test(name, test_name))
            && let Err(e) = std::fs::remove_file(entry.path())
        {
            on_error(&entry.path(), e);
        }
    }
}

/// Returns the list of stale reference image filenames for this test, if any.
fn find_stale_references(
    test_name: &str,
    test_cases: &[TestCase],
    reference_dir: &Path,
) -> Option<Vec<String>> {
    if !reference_dir.exists() {
        return None;
    }

    let is_single_unnamed_case = test_cases.len() == 1 && test_cases[0].name.is_none();
    let expected: std::collections::HashSet<String> = test_cases
        .iter()
        .enumerate()
        .flat_map(|(case_index, test_case)| {
            test_case.frames.iter().map(move |&frame| {
                format!(
                    "{}.png",
                    full_test_case_name(
                        test_name,
                        case_index,
                        test_case,
                        is_single_unnamed_case,
                        Some(frame),
                    )
                )
            })
        })
        .collect();

    let entries = std::fs::read_dir(reference_dir).ok()?;
    let stale: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            if is_reference_file_for_test(&name, test_name) && !expected.contains(&name) {
                Some(name)
            } else {
                None
            }
        })
        .collect();

    if stale.is_empty() { None } else { Some(stale) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_reference_for_test_recognises_every_filename_form() {
        // Bare single-case, named case, indexed case, and frame variants.
        assert!(is_reference_file_for_test("load_image.png", "load_image"));
        assert!(is_reference_file_for_test("resize-fit_x.png", "resize"));
        assert!(is_reference_file_for_test("resize-case1.png", "resize"));
        assert!(is_reference_file_for_test(
            "resize-case2-frame10.png",
            "resize"
        ));
        assert!(is_reference_file_for_test(
            "game_of_life-frame50.png",
            "game_of_life"
        ));
        assert!(is_reference_file_for_test(
            "resize-fit_x-frame3.png",
            "resize"
        ));
    }

    #[test]
    fn is_reference_for_test_recognises_renamed_or_removed_case() {
        // The whole point of going through the filename structurally rather than
        // the current test cases: a ref left over from a case that was renamed or
        // deleted must still be claimed, so it gets flagged stale / cleaned up.
        assert!(is_reference_file_for_test(
            "resize-old_case_name.png",
            "resize"
        ));
    }

    #[test]
    fn is_reference_for_test_does_not_claim_a_sibling_test() {
        // `foo` must not swallow `foo_bar`'s refs just because it's a name prefix:
        // a sibling's name continues with snake_case chars, never our `-` separator.
        assert!(!is_reference_file_for_test("foo_bar.png", "foo"));
        assert!(!is_reference_file_for_test("foo_bar-case.png", "foo"));
        assert!(!is_reference_file_for_test("foobar.png", "foo"));
        // And an unrelated file is rejected outright.
        assert!(!is_reference_file_for_test("unrelated.png", "foo"));
    }
}
