use super::checked::{Checked, run_checked_variant};
use super::outcome::outcome_of_error;
use super::outcome::{TestOutcome, TestResult};
use super::variant::run_single_variant;
use super::{Machine, TestRunConfig};
use crate::Result;
use crate::RunMode;
use crate::graph_dump::dump_graph;
use crate::reference_files::remove_stale_references;
use crate::test_definition::{Authored, Source, TestDef, TestOutput};
use crate::test_inputs::RootSignature;
use compiler::hir_graph::ErasedHirNode;
use compiler::pin::{OutputPinSpec, PinType};
use compiler::{compile_root, rendered_output_type};
use indicatif::ProgressBar;
use runtime::operations::prelude::{DataType, Executable};
use std::collections::HashSet;
use std::ffi::OsString;
use std::sync::Arc;
use tasks::Tasks;
use utils::user_error;

pub(super) fn run_test(
    machine: &mut Machine,
    mut test: TestDef,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> Vec<TestResult> {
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
    for (source_index, source) in sources.into_iter().enumerate() {
        // Only the first source writes the shared reference; see `ReferenceRole`.
        let role = if source_index == 0 {
            ReferenceRole::Writer
        } else {
            ReferenceRole::Reader {
                writer_name: writer_name.as_deref(),
            }
        };
        let source_results = run_single_source(
            machine,
            &test,
            source,
            role,
            config,
            progress_bar,
            tmp_files_created,
        );
        results.extend(source_results);
    }
    results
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

/// Compiles one source and renders every variant with it, and returns its
/// frame results.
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
) -> Vec<TestResult> {
    let source_name = source.name;
    let label = test.label(source_name.as_deref());
    let ended_early = |outcome: TestOutcome| -> Vec<TestResult> {
        vec![TestResult {
            display_name: label.clone(),
            outcome,
        }]
    };

    // The source's node is built and compiled once, and the executable reused for every
    // variant; variants differ only by the arguments the driver gives its
    // root. The phases are run separately so `--graph` can
    // dump the pre-expansion HirGraph before compilation proceeds.
    let root = match (source.build_root)() {
        Ok(root) => root,
        Err(message) => return ended_early(outcome_of_error(&message)),
    };

    if let Some(depth) = config.graph_dump {
        let dump_str = dump_graph(&*root.node, depth, config.graph_ignore);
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

    if let Some(check) = test.check {
        let names = output_names(root.node.as_ref());
        let (executable, signature) = match compile(&machine.tasks, root.node, &label) {
            Ok(compiled) => compiled,
            Err(message) => return ended_early(outcome_of_error(&message)),
        };
        let checked = Checked {
            test,
            check,
            executable: &executable,
            signature: &signature,
            names: &names,
            authored: &root.authored,
            source: source_name.as_deref(),
        };
        return (0..test.variants.len())
            .map(|variant_index| {
                run_checked_variant(
                    &mut machine.runtime,
                    &checked,
                    variant_index,
                    config,
                    progress_bar,
                    tmp_files_created,
                )
            })
            .collect();
    }

    let compiled = match compile_source(&machine.tasks, test, root.node, &label) {
        Ok(compiled) => compiled,
        Err(message) => return ended_early(outcome_of_error(&message)),
    };

    let source_run = SourceRun {
        test,
        compiled: &compiled,
        authored: &root.authored,
        name: source_name.as_deref(),
        role,
    };

    let mut results = Vec::new();
    for variant_index in 0..test.variants.len() {
        let variant_results = run_single_variant(
            &mut machine.runtime,
            &source_run,
            variant_index,
            config,
            progress_bar,
            tmp_files_created,
        );
        results.extend(variant_results);
    }

    results
}

/// One compiled source, mid-run: the things that stay fixed while it works
/// through the test's variants. `compiled` is what it compiled to, `name` what
/// tells it apart in the output, `role` whether it may write the shared
/// reference - all resolved once by `run_single_source` and read, never
/// rebuilt, per variant.
pub(super) struct SourceRun<'a> {
    pub(super) test: &'a TestDef,
    pub(super) compiled: &'a CompiledSource,
    /// What is written into each simulation of it.
    pub(super) authored: &'a Authored,
    pub(super) name: Option<&'a str>,
    pub(super) role: ReferenceRole<'a>,
}

/// A source's root, compiled, and what is known of it before it runs.
pub(crate) struct CompiledSource {
    pub(crate) executable: Arc<Executable>,
    /// What it produces, and therefore how it is compared.
    pub(crate) output: TestOutput,
    /// The CSV header of a Table output: its members' ids, or the name of
    /// the one column it is. Empty for another output.
    pub(crate) table_header: Vec<String>,
    /// What its root takes, which a variant's `inputs` name.
    pub(crate) signature: RootSignature,
}

/// Compiles a source's built node, after checking what it outputs suits the
/// test's variants, and what its root takes. Its callees - the scenes it
/// places, its gated bodies - compile in tasks of their own, as the editor's
/// do.
pub(crate) fn compile_source(
    tasks: &Tasks,
    test: &TestDef,
    hir_node: Box<dyn ErasedHirNode>,
    label: &str,
) -> Result<CompiledSource> {
    let (output, table_header) = test_output(hir_node.as_ref())?;
    verify_variants_suit_the_output(test, output)?;
    let (executable, signature) = compile(tasks, hir_node, label)?;
    Ok(CompiledSource {
        executable,
        output,
        table_header,
        signature,
    })
}

/// Compiles a root, and what it takes.
pub(super) fn compile(
    tasks: &Tasks,
    hir_node: Box<dyn ErasedHirNode>,
    label: &str,
) -> Result<(Arc<Executable>, RootSignature)> {
    let signature = RootSignature::of_root(hir_node.as_ref())?;
    let executable = tasks.run_and_wait(format!("Compile {label}"), |task| async move {
        Ok(compile_root(hir_node, &task).await?.0)
    })?;
    let signature = signature.with_roles_read_by(&executable);
    Ok((Arc::new(executable), signature))
}

/// The name of each value the root gives, in the order a render gives them: a
/// Table's columns by their members' ids, any other output by its own name.
pub(super) fn output_names(node: &dyn ErasedHirNode) -> Vec<String> {
    (node.output_pin_specs().iter())
        .flat_map(|spec| table_header(spec).unwrap_or_else(|| vec![spec.name.clone()]))
        .collect()
}

/// What a test's graph produces, from the data type of its root node's output
/// pin as `compile_root` renders it, and the CSV header of a Table. Read before expanding, so nothing is
/// compiled to find out.
fn test_output(node: &dyn ErasedHirNode) -> Result<(TestOutput, Vec<String>)> {
    let specs = node.output_pin_specs();
    let data_types = (specs.iter())
        .map(rendered_output_type)
        .collect::<Result<Vec<_>>>()?;
    match (data_types.as_slice(), specs.as_slice()) {
        ([image], _)
            if PinType::from(image.clone())
                .connection_into(&DataType::ANY_IMAGE.into())
                .is_some() =>
        {
            Ok((TestOutput::Image, Vec::new()))
        }
        // An Event is snapshotted as the word it reads as (`text_of`).
        ([DataType::TEXT | DataType::EVENT], _) => Ok((TestOutput::Text, Vec::new())),
        (_, [spec]) if let Some(header) = table_header(spec) => Ok((TestOutput::Table, header)),
        _ => Err(user_error!(
            "a test's graph must output exactly one Image (snapshotted as a .png), one String or \
         Event (snapshotted as a .txt) or one Table or column (snapshotted as a .csv); this one \
         outputs {data_types:?}. To snapshot a value that is none of them, format it into \
         text with a conversion node such as HirFloatToText."
        )),
    }
}

/// The CSV header of `output` when it is a Table, its members' ids, or a
/// column, its name; `None` otherwise.
fn table_header(output: &OutputPinSpec) -> Option<Vec<String>> {
    let slot_type = output.pin_type.as_data_slot()?;
    if let Some(table) = slot_type.as_table() {
        return Some(
            table
                .members()
                .iter()
                .map(|member| member.id.to_string())
                .collect(),
        );
    }
    slot_type.column_type().map(|_| vec![output.name.clone()])
}

/// A text or table test has no render size and no SSIM tolerance, so a
/// variant declaring one is a config error rather than something to ignore.
fn verify_variants_suit_the_output(test: &TestDef, output: TestOutput) -> Result<()> {
    match output {
        TestOutput::Image => return Ok(()),
        TestOutput::Text | TestOutput::Table => {}
    }
    for (variant_index, variant) in test.variants.iter().enumerate() {
        let declared = variant.image_only_keys_declared();
        if declared.is_empty() {
            continue;
        }
        return Err(user_error!(
            "variant '{}' declares {} - which only mean something for a test that renders an \
         image, and this one does not. Remove them from its config.json5.",
            test.display_name(None, variant_index, None),
            declared.join(", "),
        ));
    }
    Ok(())
}
