use super::outcome::describe;
use super::outcome::{TestOutcome, TestResult};
use super::timing::TestTiming;
use super::variant::run_single_variant;
use super::{Machine, TestRunConfig};
use crate::Result;
use crate::RunMode;
use crate::graph_dump::dump_graph;
use crate::reference_files::remove_stale_references;
use crate::test_definition::{Source, TestDef, TestOutput};
use compiler::data_graph::ErasedDataNode;
use compiler::expand;
use compiler::ir::codegen;
use indicatif::ProgressBar;
use runtime::operations::prelude::{DataType, Module};
use std::collections::HashSet;
use std::ffi::OsString;
use std::sync::Arc;
use std::time::{Duration, Instant};
use utils::user_error;

pub(super) fn run_test(
    machine: &mut Machine,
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
    // Kept out of the loop that consumes the sources: every reader needs to be able
    // to name the source it is being compared against.
    let writer_name = sources.first().and_then(|source| source.name.clone());

    let mut results = Vec::new();
    let mut timings = Vec::new();
    for (source_index, source) in sources.into_iter().enumerate() {
        // Only the first source writes the shared reference; see `ReferenceRole`.
        let role = if source_index == 0 {
            ReferenceRole::Writer
        } else {
            ReferenceRole::Reader {
                writer_name: writer_name.as_deref(),
            }
        };
        let (source_results, timing) = run_single_source(
            machine,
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
///
/// The role decides *who writes*, never *whether the frame runs* - a frame
/// `--create-refs` skips is skipped for every source, so no reader is graded
/// against a reference this run did not write.
#[derive(Clone, Copy)]
pub(super) enum ReferenceRole<'a> {
    Writer,
    /// Carries the writer's name so a mismatch can say *which* source this one
    /// disagrees with, instead of reporting a bare score against a reference the
    /// same run just wrote.
    Reader {
        writer_name: Option<&'a str>,
    },
}

/// Compiles one source and renders every variant with it. Returns its frame
/// results and what it cost (benchmark mode only, see `run_single_variant`).
/// The source is compiled in tasks, as the editor compiles a graph; it is
/// built and rendered on this thread.
fn run_single_source(
    machine: &mut Machine,
    test: &TestDef,
    source: Source,
    role: ReferenceRole<'_>,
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

    // The source's node is built and compiled once, and the module reused for every
    // variant; variants differ only by the variable overrides applied to the
    // blackboard at render time. The phases are run separately so `--graph` can
    // dump the pre-expansion DataGraph before compilation proceeds.
    let build_start = config.benchmark.then(Instant::now);
    let built = (source.build_node)();
    let build_duration = build_start.map(|start| start.elapsed());
    let data_node = match built {
        Ok(data_node) => data_node,
        Err(message) => return fail_early(describe(&message)),
    };

    if let Some(depth) = config.graph_dump {
        let dump_str = dump_graph(&*data_node, depth, config.graph_ignore);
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
        Err(message) => return fail_early(describe(&message)),
    };
    if let Err(message) = verify_variants_suit_the_output(test, output) {
        return fail_early(describe(&message));
    }

    // Timed apart from the build: the graph dump and the checks between them
    // are not part of what compiling a test costs. Its callees - the scenes it
    // places, its gated bodies - compile in tasks of their own, as the
    // editor's do.
    let compile_start = config.benchmark.then(Instant::now);
    let compiled = machine
        .tasks
        .run_and_wait(format!("Compile {label}"), |task| async move {
            Ok(codegen(&expand(data_node)?, &task).await?.0)
        });
    let module = match compiled {
        Ok(module) => Arc::new(module),
        Err(message) => return fail_early(describe(&message)),
    };
    let compile_duration = build_duration
        .map(|build| build + compile_start.map_or(Duration::ZERO, |start| start.elapsed()));

    let source_run = SourceRun {
        test,
        module: &module,
        name: source_name.as_deref(),
        role,
        output,
    };

    let mut results = Vec::new();
    let mut variant_timings = Vec::new();
    for variant_index in 0..test.variants.len() {
        let (variant_results, variant_timing) = run_single_variant(
            &mut machine.runtime,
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
/// through the test's variants. `module` is what it compiled to, `name` what tells
/// it apart in the output, `role` whether it may write the shared reference,
/// `output` what it produces and therefore how it is compared - all resolved once
/// by `run_single_source` and read, never rebuilt, per variant.
pub(super) struct SourceRun<'a> {
    pub(super) test: &'a TestDef,
    pub(super) module: &'a Arc<Module>,
    pub(super) name: Option<&'a str>,
    pub(super) role: ReferenceRole<'a>,
    pub(super) output: TestOutput,
}

/// What a test's graph produces, from the data type of its root node's output
/// pin. Read before expanding, so nothing is compiled to find out.
fn test_output(node: &dyn ErasedDataNode) -> Result<TestOutput> {
    let data_types: Vec<DataType> = node
        .output_pin_specs()
        .iter()
        .map(|spec| spec.data_type.clone())
        .collect();
    match data_types.as_slice() {
        [DataType::Image] => Ok(TestOutput::Image),
        [DataType::String] => Ok(TestOutput::Text),
        _ => Err(user_error!(
            "a test's graph must output exactly one Image (snapshotted as a .png) or one String \
         (snapshotted as a .txt); this one outputs {data_types:?}. To snapshot a value that \
         is neither, format it into text with a conversion node such as DtnFloatToText."
        )),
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
        return Err(user_error!(
            "variant '{}' declares {} - which only mean something for a test that renders an \
         image, and this one outputs text. Remove them from its config.json5.",
            test.display_name(None, variant_index, None),
            declared.join(", "),
        ));
    }
    Ok(())
}
