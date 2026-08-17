//! Executes discovered tests: compiles each of a test's sources once, renders
//! every variant's frames headlessly with it, and either compares against a
//! reference, writes one, or dumps a preview to `tmp/` (per `RunMode`). The test
//! vocabulary it operates on lives in `test_definition`.

use crate::Result;
use crate::apply_variable_overrides::apply_variable_overrides;
use crate::compare_images::{DEFAULT_SSIM, compare_images};
use crate::reference_files::{remove_reference_of_other_kind, remove_stale_references};
use crate::test_definition::{Source, TestDef, TestOutput, Variant};
use crate::{PreviewSize, RunMode};
use colored::Colorize;
use compiler::data_graph::ErasedDataNode;
use compiler::expand;
use compiler::ir::codegen;
use indicatif::{ProgressBar, ProgressStyle};
use runtime::operations::prelude::DataType;
use runtime::operations::prelude::RtFunctionDesc;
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
/// `run_single_variant`. Leaf comparison helpers take only the fields they
/// need (`tmp_dir`) rather than the whole config.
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
    pub benchmark: bool,
    pub graph_dump: Option<usize>,
    pub graph_ignore: &'a [String],
}

impl TestRunConfig<'_> {
    /// Where references are read from. Writing always targets `reference_dir`,
    /// which is safe because `--refs-override` is rejected in the write modes.
    fn reference_dir_to_read(&self) -> &Path {
        self.refs_override.unwrap_or(self.reference_dir)
    }
}

/// Runs every test and returns the results, plus the set of file names written
/// into `tmp/` (tmp is flat) so the caller can delete stale leftovers.
pub fn run_tests(tests: Vec<TestDef>, config: &TestRunConfig) -> (TestsSummary, HashSet<OsString>) {
    let mut summary = TestsSummary::default();
    let mut all_results: Vec<TestResult> = Vec::new();
    let mut all_timings: Vec<TestTiming> = Vec::new();
    let mut runtime = Runtime::new_headless();
    let mut tmp_files_created: HashSet<OsString> = HashSet::new();

    // Every source renders every variant and every one of its frames, so the
    // source count is the one uniform multiplier - frame counts already vary from
    // variant to variant.
    let total = tests
        .iter()
        .map(|def| {
            def.sources.len()
                * def
                    .variants
                    .iter()
                    .map(|variant| variant.frames.len())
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
        let (results, timings) = run_test(
            &mut runtime,
            test,
            config,
            &progress_bar,
            &mut tmp_files_created,
        );
        all_timings.extend(timings);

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
        print_benchmark_results(&all_timings);
    }

    (summary, tmp_files_created)
}

fn format_result_line(result: &TestResult, verbose: bool) -> Option<String> {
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
        TestOutcome::MissingReference => Some(format!(
            "  {}: {name}: run with --create-refs to generate it",
            "MISSING REFERENCE".yellow()
        )),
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
                rendered_size.width,
                rendered_size.height,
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

fn print_benchmark_results(timings: &[TestTiming]) {
    println!("Benchmark results (slowest first):");

    let mut by_compile_time: Vec<&TestTiming> = timings.iter().collect();
    by_compile_time.sort_by_key(|timing| std::cmp::Reverse(timing.compile));
    println!("  Compile (once per source):");
    for timing in &by_compile_time {
        println!(
            "  {:>10.2}ms  {}",
            timing.compile.as_secs_f64() * 1000.0,
            timing.label,
        );
    }

    let mut variant_timings: Vec<&VariantTiming> =
        timings.iter().flat_map(|timing| &timing.variants).collect();
    variant_timings.sort_by_key(|variant| std::cmp::Reverse(variant.render_per_frame()));
    println!("  Render per variant (average per frame):");
    for variant in &variant_timings {
        // The breakdown only earns its place when there is more than one frame to
        // break down.
        let across_frames = if variant.frame_renders.len() > 1 {
            format!(
                ", {} frames, {:.2}ms total",
                variant.frame_renders.len(),
                variant.render_total().as_secs_f64() * 1000.0,
            )
        } else {
            String::new()
        };
        println!(
            "  {:>10.2}ms  {}  (instantiate {:.2}ms{across_frames})",
            variant.render_per_frame().as_secs_f64() * 1000.0,
            variant.label,
            variant.instantiate.as_secs_f64() * 1000.0,
        );
    }

    let all_variants = || timings.iter().flat_map(|timing| &timing.variants);
    let compile_total: Duration = timings.iter().map(|timing| timing.compile).sum();
    let instantiate_total: Duration = all_variants().map(|variant| variant.instantiate).sum();
    let render_total: Duration = all_variants().map(VariantTiming::render_total).sum();
    println!(
        "  Total compile time:     {:.2}s",
        compile_total.as_secs_f64()
    );
    println!(
        "  Total instantiate time: {:.2}s",
        instantiate_total.as_secs_f64()
    );
    println!(
        "  Total render time:      {:.2}s",
        render_total.as_secs_f64()
    );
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
    mut test: TestDef,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> (Vec<TestResult>, Vec<TestTiming>) {
    // In write modes, wipe stale refs so removed variants don't linger. Valid
    // refs are kept: UpdateRefs overwrites them anyway, CreateMissingRefs
    // deliberately leaves them. (Stale tmp diffs are handled by the post-run
    // cleanup in `main`.) Done before compiling anything, so a source that fails
    // to compile doesn't leave them behind.
    if matches!(
        config.run_mode,
        RunMode::UpdateRefs | RunMode::CreateMissingRefs
    ) {
        remove_stale_references(&test, config.reference_dir);
    }

    // Moved out so each source's `FnOnce` builder can be consumed while the rest
    // of the `TestDef` stays borrowable for the naming calls. Nothing reads
    // `test.sources` afterwards - a source is told apart by its own `name`, which
    // its constructor already resolved.
    let sources = std::mem::take(&mut test.sources);

    let mut results = Vec::new();
    let mut timings = Vec::new();
    for (source_index, source) in sources.into_iter().enumerate() {
        // Only the first source writes the shared reference; see `ReferenceRole`.
        let role = if source_index == 0 {
            ReferenceRole::Writer
        } else {
            ReferenceRole::Reader
        };
        let (source_results, timing) = run_single_source(
            runtime,
            &test,
            source,
            role,
            config,
            progress_bar,
            tmp_files_created,
        );
        results.extend(source_results);
        timings.extend(timing);
    }
    (results, timings)
}

/// Which side of the shared reference a source sits on, in the write modes. All
/// of a test's sources are compared against one image, so letting each of them
/// write it would silently keep whichever ran last. The first source writes it
/// and the others are compared against what it just wrote, so `--update-refs`
/// reports a disagreement between sources immediately rather than hiding it
/// until the next compare run. Which source comes first is arbitrary (the entry
/// files are walked in sorted order), only deterministic. Why not "only the first
/// source runs at all": `158-Test Sources.md`.
#[derive(Clone, Copy)]
enum ReferenceRole {
    Writer,
    Reader,
}

/// Compiles one source and renders every variant with it. Returns its frame
/// results and what it cost (benchmark mode only, see `run_single_variant`).
fn run_single_source(
    runtime: &mut Runtime,
    test: &TestDef,
    source: Source,
    role: ReferenceRole,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> (Vec<TestResult>, Option<TestTiming>) {
    let source_name = source.name;
    let label = test.label(source_name.as_deref());
    let fail_early = |message: String| -> (Vec<TestResult>, Option<TestTiming>) {
        (
            vec![TestResult {
                display_name: label.clone(),
                outcome: TestOutcome::Failed(message),
            }],
            None,
        )
    };

    // The source's node is built and compiled once, and the desc reused for every
    // variant; variants differ only by the variable overrides applied to the
    // blackboard at render time. The phases are run separately so `--graph` can
    // dump the pre-expansion DataGraph before compilation proceeds.
    let compile_start = config.benchmark.then(Instant::now);
    let data_node = match (source.build_node)() {
        Ok(data_node) => data_node,
        Err(message) => return fail_early(message.to_string()),
    };

    if let Some(depth) = config.graph_dump {
        let dump_str = crate::graph_dump::dump_graph(&*data_node, depth, config.graph_ignore);
        if !dump_str.is_empty() {
            // tmp is flat, so the file uses the flat spelling, not `label`'s path one.
            let file_name = format!("{}.mermaid", test.tmp_label(source_name.as_deref()));
            let file_path = config.tmp_dir.join(&file_name);
            if let Err(e) = std::fs::write(&file_path, dump_str) {
                eprintln!(
                    "Failed to write graph dump to {}: {}",
                    file_path.display(),
                    e
                );
            } else {
                tmp_files_created.insert(file_name.into());
            }
        }
    }

    let output = match test_output(data_node.as_ref()) {
        Ok(output) => output,
        Err(message) => return fail_early(message.to_string()),
    };
    if let Err(message) = verify_variants_suit_the_output(test, output) {
        return fail_early(message.to_string());
    }

    let graph = match expand(data_node) {
        Ok(graph) => graph,
        Err(message) => return fail_early(message.to_string()),
    };

    // Paused around the graph dump above: that's a debug side-effect, not part of
    // what compiling a test costs.
    let build_and_expand_duration = compile_start.map(|start| start.elapsed());

    let codegen_start = config.benchmark.then(Instant::now);
    let desc = match codegen(&graph) {
        Ok(desc) => desc,
        Err(message) => return fail_early(message.to_string()),
    };
    let compile_duration = build_and_expand_duration.map(|build_and_expand| {
        build_and_expand + codegen_start.map_or(Duration::ZERO, |start| start.elapsed())
    });

    let source_run = SourceRun {
        test,
        desc: &desc,
        name: source_name.as_deref(),
        role,
        output,
    };

    let mut results = Vec::new();
    let mut variant_timings = Vec::new();
    for variant_index in 0..test.variants.len() {
        let (variant_results, variant_timing) = run_single_variant(
            runtime,
            &source_run,
            variant_index,
            config,
            progress_bar,
            tmp_files_created,
        );
        results.extend(variant_results);
        variant_timings.push(variant_timing);
    }

    let timing = compile_duration.map(|compile| TestTiming {
        label,
        compile,
        variants: variant_timings,
    });
    (results, timing)
}

/// One compiled source, mid-run: the things that stay fixed while it works
/// through the test's variants. `desc` is what it compiled to, `name` what tells
/// it apart in the output, `role` whether it may write the shared reference,
/// `output` what it produces and therefore how it is compared - all resolved once
/// by `run_single_source` and read, never rebuilt, per variant.
struct SourceRun<'a> {
    test: &'a TestDef,
    desc: &'a RtFunctionDesc,
    name: Option<&'a str>,
    role: ReferenceRole,
    output: TestOutput,
}

/// What a test's graph produces, from the data type of its root node's output
/// pin. Read before expanding, so nothing is compiled to find out.
fn test_output(node: &dyn ErasedDataNode) -> Result<TestOutput> {
    let data_types: Vec<DataType> = node
        .output_pin_specs()
        .iter()
        .map(|spec| spec.data_type)
        .collect();
    match data_types.as_slice() {
        [DataType::Image] => Ok(TestOutput::Image),
        [DataType::String] => Ok(TestOutput::Text),
        _ => Err(format!(
            "a test's graph must output exactly one Image (snapshotted as a .png) or one String \
             (snapshotted as a .txt); this one outputs {data_types:?}. To snapshot a value that \
             is neither, format it into text with a conversion node such as DtnFloatToText."
        )
        .into()),
    }
}

/// A text test has no render size and no SSIM tolerance, so a variant declaring
/// one is a config error rather than something to ignore.
fn verify_variants_suit_the_output(test: &TestDef, output: TestOutput) -> Result<()> {
    if output != TestOutput::Text {
        return Ok(());
    }
    for (variant_index, variant) in test.variants.iter().enumerate() {
        let declared = variant.image_only_keys_declared();
        if declared.is_empty() {
            continue;
        }
        return Err(format!(
            "variant '{}' declares {} - which only mean something for a test that renders an \
             image, and this one outputs text. Remove them from its config.json5.",
            test.display_name(None, variant_index, None),
            declared.join(", "),
        )
        .into());
    }
    Ok(())
}

/// Returns its frame results and what the variant cost. The timing is only populated
/// in benchmark mode; outside it every duration stays `ZERO` and the caller drops
/// the whole `TestTiming`.
fn run_single_variant(
    runtime: &mut Runtime,
    source_run: &SourceRun,
    variant_index: usize,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> (Vec<TestResult>, VariantTiming) {
    let SourceRun {
        test,
        desc,
        name: source,
        role,
        output,
    } = *source_run;

    let variant = &test.variants[variant_index];
    let mut results = Vec::new();
    let mut timing = VariantTiming {
        label: test.display_name(source, variant_index, None),
        instantiate: Duration::ZERO,
        frame_renders: Vec::new(),
    };

    let failed = |frame: Option<u32>, message: String| TestResult {
        display_name: test.display_name(source, variant_index, frame),
        outcome: TestOutcome::Failed(message),
    };

    // Writing the shared reference is the first source's job alone, so for every
    // other one a write mode becomes a comparison against what it wrote.
    let run_mode = match role {
        ReferenceRole::Writer => config.run_mode,
        ReferenceRole::Reader => match config.run_mode {
            RunMode::UpdateRefs | RunMode::CreateMissingRefs => RunMode::Compare,
            RunMode::Compare | RunMode::Preview(_) => config.run_mode,
        },
    };

    // Reset the runtime, preserving the expensive wgpu context.
    // In benchmark mode, reset GPU caches so each test starts fair.
    runtime.reset(config.benchmark /* reset_gpu_caches */);

    let instantiate_start = config.benchmark.then(Instant::now);

    let mut blackboard = match build_test_blackboard(desc, variant) {
        Ok(b) => b,
        Err(e) => {
            results.push(failed(None, e.to_string()));
            return (results, timing);
        }
    };

    if let Err(e) = runtime.set_rt_function(desc) {
        results.push(failed(None, format!("Failed to set op sequence: {e}")));
        return (results, timing);
    }

    timing.instantiate = instantiate_start.map_or(Duration::ZERO, |start| start.elapsed());

    // Sort frames so we can render them in order, only advancing forward.
    let mut sorted_frames = variant.frames.clone();
    sorted_frames.sort();

    let mut current_frame: u32 = 0;

    for &target_frame in &sorted_frames {
        let display_name = test.display_name(source, variant_index, Some(target_frame));
        if let Some(progress_bar) = &progress_bar {
            progress_bar.set_position(progress_bar.position() + 1);
            progress_bar.set_message(display_name.clone());
        }
        let reference_path = test.ref_file_path(variant_index, Some(target_frame), output);
        let read_path = config.reference_dir_to_read().join(&reference_path);
        let write_path = config.reference_dir.join(&reference_path);

        if run_mode == RunMode::CreateMissingRefs && write_path.exists() {
            continue;
        }

        // An override set holds only the frames it still has something to say about,
        // so one it doesn't cover is skipped *before* rendering - there is nothing to
        // compare against, and nothing to take a size from.
        // TODO(Tests): skip the whole test before *compiling* it when the override
        // set covers none of its frames - `expected_ref_file_stems` already gives
        // that answer in `run_test`. Not worth it while the set is nearly complete,
        // but as tests graduate out of it a `--group _extras_with_refs` run will
        // increasingly pay a model import and codegen (up to 3s each) to then skip.
        if config.refs_override.is_some() && !read_path.exists() {
            results.push(TestResult {
                display_name,
                outcome: TestOutcome::NotInReferenceSet,
            });
            continue;
        }

        // Only an image test has a render size. A text one has none at all, and a
        // node that reaches for it is an error rather than something handed a
        // made-up value.
        let render_size = match output {
            TestOutput::Image => match render_size(config, variant, &read_path) {
                Ok(render_size) => Some(render_size),
                Err(message) => {
                    results.push(failed(Some(target_frame), message.to_string()));
                    continue;
                }
            },
            TestOutput::Text => None,
        };

        let (produced, render_duration) = match produce_up_to_target_frame(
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
                return (results, timing);
            }
        };

        let tmp_file_stem = test.tmp_file_stem(source, variant_index, Some(target_frame));
        let outcome = match run_mode {
            RunMode::Compare => compare_with_reference(
                &produced,
                &read_path,
                config.tmp_dir,
                &tmp_file_stem,
                variant.ssim.unwrap_or(DEFAULT_SSIM),
                tmp_files_created,
            ),
            RunMode::UpdateRefs | RunMode::CreateMissingRefs => {
                match save_reference(&produced, &write_path, output, config.verbose) {
                    Ok(()) => TestOutcome::ReferenceCreated,
                    Err(message) => TestOutcome::Failed(message.to_string()),
                }
            }
            RunMode::Preview(_) => {
                save_preview(&produced, config.tmp_dir, &tmp_file_stem, tmp_files_created);
                TestOutcome::Preview(match &produced {
                    Produced::Image { rendered_size, .. } => PreviewOutcome::Image {
                        rendered_size: *rendered_size,
                    },
                    Produced::Text(text) => PreviewOutcome::Text(inline_text(text)),
                })
            }
        };

        results.push(TestResult {
            display_name,
            outcome,
        });
        timing.frame_renders.extend(render_duration);

        current_frame = target_frame + 1;
    }

    (results, timing)
}

/// Size to render one frame at. An override run follows the reference it is about to
/// be compared against, because a foreign set was rendered at its own resolutions -
/// which is what frees the tests themselves from declaring one (see
/// `152-Model Reference Sets.md`). Otherwise `--preview` wins when it named a size,
/// else the variant's own.
fn render_size(
    config: &TestRunConfig,
    variant: &Variant,
    reference_path: &Path,
) -> Result<ImageSize> {
    if config.refs_override.is_some() {
        // The caller has already established that the file exists, so a failure here
        // is a damaged PNG, not a reference we simply don't have.
        let (width, height) = image::image_dimensions(reference_path).map_err(|e| {
            format!(
                "Failed to read the size of the override reference '{}': {e}",
                reference_path.display()
            )
        })?;
        return Ok(ImageSize { width, height });
    }
    let declared = variant.render_size();
    Ok(match config.run_mode {
        RunMode::Preview(PreviewSize::Resolution(size)) => size,
        RunMode::Preview(PreviewSize::Scale(scale)) => ImageSize {
            width: ((declared.width as f32 * scale).round() as u32).max(1),
            height: ((declared.height as f32 * scale).round() as u32).max(1),
        },
        RunMode::Preview(PreviewSize::Unspecified)
        | RunMode::Compare
        | RunMode::UpdateRefs
        | RunMode::CreateMissingRefs => declared,
    })
}

/// Locks Date/Time to fixed values so renders are deterministic, then applies
/// the variant's variable overrides.
fn build_test_blackboard(desc: &RtFunctionDesc, variant: &Variant) -> Result<Blackboard> {
    let mut blackboard = Blackboard::default();

    register_system_variables(&mut blackboard);
    // Every unit's declarations, the root's and each gated body's.
    for (id, variable) in desc.all_variables() {
        blackboard.register(id.clone(), variable.clone());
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

    if !variant.variables.is_empty() {
        apply_variable_overrides(&mut blackboard, &variant.variables)
            .map_err(|e| format!("Failed to apply variable overrides: {e}"))?;
    }

    Ok(blackboard)
}

/// One frame's worth of output, in whichever form its test produces.
enum Produced {
    /// Carries the size it was rendered at, so no later step has to pair the
    /// image back up with a size that may or may not exist.
    Image {
        cpu_image: image::RgbaImage,
        rendered_size: ImageSize,
    },
    Text(String),
}

/// Advance the runtime up to `target_frame` (producing and discarding intermediate
/// frames), then produce the target frame. `render_size` is `Some` exactly when the
/// test outputs an image; `None` runs the graph for its value instead. The benchmark
/// timing only covers the target frame - intermediates are warm-up.
fn produce_up_to_target_frame(
    runtime: &mut Runtime,
    blackboard: &mut Blackboard,
    render_size: Option<ImageSize>,
    current_frame: &mut u32,
    target_frame: u32,
    benchmark: bool,
) -> Result<(Produced, Option<Duration>)> {
    let advance = |runtime: &mut Runtime, blackboard: &mut Blackboard| -> Result<()> {
        runtime.update_variables(blackboard);
        match render_size {
            Some(render_size) => {
                runtime.render(blackboard, render_size)?;
            }
            None => {
                runtime.execute_value(blackboard)?;
            }
        }
        Ok(())
    };

    while *current_frame < target_frame {
        advance(runtime, blackboard)
            .map_err(|e| format!("Failed on intermediate frame {current_frame}: {e}"))?;
        *current_frame += 1;
    }

    runtime.update_variables(blackboard);
    let start = benchmark.then(Instant::now);
    let produced = match render_size {
        Some(render_size) => {
            let image_data = runtime
                .render(blackboard, render_size)
                .map_err(|e| format!("Failed to render: {e}"))?;
            let cpu_image = runtime
                .to_cpu_image_rgba8(&image_data)
                .map_err(|e| format!("Failed to get cpu data: {e}"))?;
            Produced::Image {
                cpu_image,
                rendered_size: render_size,
            }
        }
        None => {
            let value = runtime
                .execute_value(blackboard)
                .map_err(|e| format!("Failed to execute: {e}"))?
                .ok_or("the graph has no output node, so it produced nothing to snapshot")?;
            let Value::String(text) = value else {
                return Err(format!(
                    "expected the graph to output a String, got {:?} (its output pin said String)",
                    DataType::of_value(&value)
                )
                .into());
            };
            Produced::Text(text.0)
        }
    };
    Ok((produced, start.map(|s| s.elapsed())))
}

fn save_reference(
    produced: &Produced,
    reference_path: &Path,
    output: TestOutput,
    verbose: bool,
) -> Result<()> {
    if let Some(reference_folder) = reference_path.parent() {
        std::fs::create_dir_all(reference_folder).map_err(|e| {
            format!(
                "Failed to create folders '{}': {e}",
                reference_folder.display()
            )
        })?;
    }
    match produced {
        Produced::Image { cpu_image, .. } => cpu_image.save(reference_path).map_err(|e| {
            format!(
                "Failed to save reference image '{}': {e}",
                reference_path.display()
            )
        })?,
        Produced::Text(text) => std::fs::write(reference_path, text).map_err(|e| {
            format!(
                "Failed to save reference text '{}': {e}",
                reference_path.display()
            )
        })?,
    }
    // A test that switched between an image and a string leaves the reference it
    // used to write; this is the first moment we know which one that is.
    remove_reference_of_other_kind(reference_path, output, verbose)?;
    if verbose {
        let link = utils::file_link_in_terminal(reference_path);
        println!("  Updated reference: {link}");
    }
    Ok(())
}

/// Save a preview into `tmp/` for eyeballing. No comparison, no reference
/// touched. A short text is *also* printed on the result line (see
/// `PreviewOutcome`), but it is written here either way so it can be diffed and
/// so it sits in `tmp/` alongside the image previews.
fn save_preview(
    produced: &Produced,
    tmp_dir: &Path,
    tmp_file_stem: &str,
    tmp_files_created: &mut HashSet<OsString>,
) {
    let file_name = format!("{tmp_file_stem}.{}", produced.extension());
    let preview_path = tmp_dir.join(&file_name);
    if let Err(e) = produced.write_to(&preview_path) {
        eprintln!("{}: {e}", "WARNING".yellow());
        return;
    }
    tmp_files_created.insert(file_name.into());
}

impl Produced {
    fn extension(&self) -> &'static str {
        match self {
            Produced::Image { .. } => TestOutput::Image.extension(),
            Produced::Text(_) => TestOutput::Text.extension(),
        }
    }

    fn write_to(&self, path: &Path) -> Result<()> {
        match self {
            Produced::Image { cpu_image, .. } => cpu_image
                .save(path)
                .map_err(|e| format!("Failed to save image '{}': {e}", path.display()))?,
            Produced::Text(text) => std::fs::write(path, text)
                .map_err(|e| format!("Failed to save text '{}': {e}", path.display()))?,
        }
        Ok(())
    }
}

/// A snapshot short enough to read in the run's output, indented so it reads as
/// part of the line above. `None` for a long one - it lives in `tmp/`, and dumping
/// it here would bury the failures around it.
fn inline_text(text: &str) -> Option<String> {
    const MAX_LINES: usize = 5;
    const MAX_CHARACTERS: usize = 400;
    (text.lines().count() <= MAX_LINES && text.len() <= MAX_CHARACTERS).then(|| {
        text.lines()
            .map(|line| format!("      {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn compare_with_reference(
    produced: &Produced,
    reference_path: &Path,
    tmp_dir: &Path,
    tmp_file_stem: &str,
    min_ssim: f64,
    tmp_files_created: &mut HashSet<OsString>,
) -> TestOutcome {
    let failure = match produced {
        Produced::Image { cpu_image, .. } => {
            let reference_image = match image::open(reference_path) {
                Ok(image) => image,
                Err(_) => return TestOutcome::MissingReference,
            };
            let comparison = match compare_images(cpu_image, &reference_image.to_rgba8(), min_ssim)
            {
                Ok(comparison) => comparison,
                Err(message) => return TestOutcome::Failed(message.to_string()),
            };
            if comparison.passed {
                return TestOutcome::Passed {
                    ssim: Some(comparison.ssim),
                };
            }
            format!("SSIM {:.3}", comparison.ssim)
        }
        Produced::Text(text) => {
            let Ok(reference_text) = std::fs::read_to_string(reference_path) else {
                return TestOutcome::MissingReference;
            };
            // Exact: text has no tolerance to spend, and a graph that formats its
            // own output has already made every rounding choice there is to make.
            if *text == reference_text {
                return TestOutcome::Passed { ssim: None };
            }
            text_difference(text, &reference_text)
        }
    };

    // Save what we produced and copy the reference beside it, so the two can be
    // diffed - and so a failure is findable by browsing `tmp/`.
    let new_name = format!("{tmp_file_stem}-new.{}", produced.extension());
    let reference_copy_name = format!("{tmp_file_stem}-reference.{}", produced.extension());
    let new_path = tmp_dir.join(&new_name);
    let reference_copy_path = tmp_dir.join(&reference_copy_name);

    if let Err(e) = produced.write_to(&new_path) {
        return TestOutcome::Failed(e.to_string());
    }
    if let Err(e) = std::fs::copy(reference_path, &reference_copy_path) {
        return TestOutcome::Failed(format!(
            "Failed to copy the reference to '{}': {e}",
            reference_copy_path.display()
        ));
    }

    tmp_files_created.insert(new_name.into());
    tmp_files_created.insert(reference_copy_name.into());

    TestOutcome::Failed(failure)
}

/// How two snapshots differ, spelled for the failure line: both in full when they
/// are short, otherwise where they part company (the rest is in `tmp/`).
fn text_difference(produced: &str, reference: &str) -> String {
    if let Some(produced_inline) = inline_text(produced)
        && let Some(reference_inline) = inline_text(reference)
    {
        return format!(
            "text differs\n    expected:\n{reference_inline}\n    got:\n{produced_inline}"
        );
    }
    let where_they_part = produced
        .lines()
        .zip(reference.lines())
        .position(|(produced, reference)| produced != reference)
        .map(|line_index| format!("from line {}", line_index + 1))
        // Every line they have in common matches, so one simply runs out first -
        // or, if they are the same length, they differ only in trailing whitespace.
        .unwrap_or_else(|| "in trailing lines or whitespace".to_owned());
    format!(
        "text differs {where_they_part} ({} lines expected, {} produced)",
        reference.lines().count(),
        produced.lines().count(),
    )
}

struct TestResult {
    display_name: String,
    outcome: TestOutcome,
}

/// What one source of a test cost, in benchmark mode only. Split along the
/// source/variant boundary because that is where the costs actually live:
/// compiling happens once per source, everything after it happens per variant.
struct TestTiming {
    /// `TestDef::label` - the name plus kind and group (and the source, for a test
    /// with several), since a bare test name is not unique and these rows are
    /// there to be compared against each other.
    label: String,
    /// Building the source's node + `expand` + `codegen`. Paid once per source,
    /// and for the model kind it is where the mesh and its textures are read off
    /// disk - so a multi-source model test legitimately pays it N times.
    compile: Duration,
    variants: Vec<VariantTiming>,
}

/// What one test variant cost. Its own row in the report, since variants of the same test
/// can differ wildly - a variable override can swap in a bigger image, more
/// iterations, or a heavier code path.
struct VariantTiming {
    /// `TestDef::display_name` with no frame: the test's label when it declares a
    /// single variant, `<kind>/<group>/<test>-<variant>` when it declares several.
    /// Same spelling as the variant's reference images, minus the frame.
    label: String,
    /// Blackboard + `set_rt_function`.
    instantiate: Duration,
    /// One entry per frame this variant rendered.
    frame_renders: Vec<Duration>,
}

impl VariantTiming {
    fn render_total(&self) -> Duration {
        self.frame_renders.iter().sum()
    }

    /// What one frame of this variant costs - the number that says how expensive it is,
    /// as opposed to how many frames it happens to declare. `ZERO` when it rendered
    /// nothing (it failed before getting there).
    fn render_per_frame(&self) -> Duration {
        self.render_total()
            .checked_div(self.frame_renders.len() as u32)
            .unwrap_or(Duration::ZERO)
    }
}

enum TestOutcome {
    /// Comparison ran and passed. `ssim` is the score an image comparison
    /// reached; `None` for a text snapshot, which is compared exactly and so has
    /// no score to report.
    Passed {
        ssim: Option<f64>,
    },
    /// Either an SSIM mismatch or any other failure (render/IO/compile error message).
    Failed(String),
    MissingReference,
    /// Not compared, because `--refs-override` names a set that holds no image for
    /// this frame. Not a failure: the set is allowed to be partial, and shrinking it
    /// is how a test graduates once we match its reference exactly.
    NotInReferenceSet,
    ReferenceCreated,
    /// Written to `tmp/` for eyeballing (preview mode); not compared.
    Preview(PreviewOutcome),
}

/// What one preview produced. An image's line can only report its size - the
/// picture is in `tmp/` - while a text one can carry the snapshot itself, which
/// is the whole thing the dev asked to see.
enum PreviewOutcome {
    Image {
        rendered_size: ImageSize,
    },
    /// The snapshot, when it is short enough to read inline; `None` when it is
    /// long and only `tmp/` has it.
    Text(Option<String>),
}

#[derive(Default)]
pub struct TestsSummary {
    pub passed: u32,
    pub failed: u32,
    pub missing_references: u32,
    /// Frames the `--refs-override` set holds no image for. Reported so the run says
    /// how much of the set it actually covered - the number a graduating test moves.
    pub not_in_reference_set: u32,
    pub references_created: u32,
}

impl TestsSummary {
    fn record(&mut self, result: &TestResult) {
        match &result.outcome {
            TestOutcome::Passed { .. } => self.passed += 1,
            TestOutcome::Failed(_) => self.failed += 1,
            TestOutcome::MissingReference => self.missing_references += 1,
            TestOutcome::NotInReferenceSet => self.not_in_reference_set += 1,
            TestOutcome::ReferenceCreated => self.references_created += 1,
            TestOutcome::Preview { .. } => {}
        }
    }
}
