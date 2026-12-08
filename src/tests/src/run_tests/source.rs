use super::checked::run_checked_source;
use super::outcome::outcome_of_error;
use super::outcome::{TestOutcome, TestResult};
use super::variant::run_single_variant;
use super::{Machine, TestRunConfig, isolating_panics, run_variant_isolating_panics};
use crate::Result;
use crate::RunMode;
use crate::graph_dump::dump_graph;
use crate::reference_files::remove_stale_references;
use crate::test_definition::{
    Authored, ComparedVariant, Judgement, Root, Source, TestDef, TestOutput,
};
use crate::test_inputs::RootSignature;
use compiler::hir_graph::ErasedHirNode;
use compiler::pin::{OutputPinSpec, PinType};
use compiler::{CompileDebugOptions, compile_root, rendered_output_type};
use indicatif::ProgressBar;
use runtime::operations::prelude::{DataType, Executable};
use slots::{LeafType, SlotType, Wrappers};
use std::collections::HashSet;
use std::ffi::OsString;
use std::sync::Arc;
use tasks::Tasks;
use utils::user_error;

/// Runs every source of `test` and gives their results. Errs only when the
/// run cannot go on: no machine replaces one a panic left (`isolating_panics`).
pub(super) fn run_test(
    machine: &mut Machine,
    mut test: TestDef,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> Result<Vec<TestResult>> {
    // Moved out so each source's `FnOnce` builder can be consumed while the rest
    // of the `TestDef` stays borrowable for the naming calls. Nothing reads
    // `test.sources` afterwards - a source is told apart by its own `name`, which
    // its constructor already resolved.
    let sources = std::mem::take(&mut test.sources);
    let judgement = match &test.judgement {
        Ok(judgement) => judgement,
        Err(error) => {
            return Ok(vec![TestResult {
                display_name: test.label(None),
                outcome: outcome_of_error(error),
            }]);
        }
    };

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

    // Kept out of the loop that consumes the sources: every reader needs to be able
    // to name the source it is being compared against.
    let writer_name = sources.first().and_then(|source| source.name.clone());

    let mut results = Vec::new();
    for (source_index, source) in sources.into_iter().enumerate() {
        let source_results = match judgement {
            Judgement::Compared(variants) => {
                // Only the first source writes the shared reference; see `ReferenceRole`.
                let role = if source_index == 0 {
                    ReferenceRole::Writer
                } else {
                    ReferenceRole::Reader {
                        writer_name: writer_name.as_deref(),
                    }
                };
                run_compared_source(
                    machine,
                    &test,
                    variants,
                    source,
                    role,
                    config,
                    progress_bar,
                    tmp_files_created,
                )?
            }
            Judgement::Checked { check, variants } => run_checked_source(
                machine,
                &test,
                *check,
                variants,
                source,
                config,
                progress_bar,
                tmp_files_created,
            )?,
        };
        results.extend(source_results);
    }
    Ok(results)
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

/// Compiles one source of a compared test and renders every variant with it,
/// and returns its frame results.
/// The source is compiled in tasks, as the editor compiles a graph; it is
/// built and rendered on this thread.
#[expect(
    clippy::too_many_arguments,
    reason = "what the source is beside the run's context, as `run_checked_source` takes them"
)]
fn run_compared_source(
    machine: &mut Machine,
    test: &TestDef,
    variants: &[ComparedVariant],
    source: Source,
    role: ReferenceRole<'_>,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> Result<Vec<TestResult>> {
    let source_name = source.name.clone();

    // The source's node is built and compiled once, and the executable reused for every
    // variant; variants differ only by the arguments the driver gives its
    // root.
    let built = build_and_compile(
        machine,
        test,
        source,
        config,
        tmp_files_created,
        |tasks, root, label| {
            let compiled = compile_source(tasks, test, variants, root.node, label)?;
            Ok((compiled, root.authored))
        },
    )?;
    let (compiled, authored) = match built {
        Ok(built) => built,
        Err(result) => return Ok(vec![result]),
    };

    let source_run = SourceRun {
        test,
        variants,
        compiled: &compiled,
        authored: &authored,
        name: source_name.as_deref(),
        role,
    };

    let mut results = Vec::new();
    for variant_index in 0..variants.len() {
        let variant_results = run_variant_isolating_panics(
            machine,
            || test.display_name(variants, source_name.as_deref(), variant_index, None),
            |machine, results| {
                run_single_variant(
                    &mut machine.runtime,
                    &source_run,
                    variant_index,
                    config,
                    progress_bar,
                    tmp_files_created,
                    results,
                );
            },
        )?;
        results.extend(variant_results);
    }

    Ok(results)
}

/// The source's root built and compiled by `compile`, and dumped first when
/// `--graph` asks, its panics isolated (`isolating_panics`): `Err` the one
/// result the whole source comes to when either fails. Errs only when the run
/// cannot go on.
pub(super) fn build_and_compile<T>(
    machine: &mut Machine,
    test: &TestDef,
    source: Source,
    config: &TestRunConfig,
    tmp_files_created: &mut HashSet<OsString>,
    compile: impl FnOnce(&Tasks, Root, &str) -> Result<T>,
) -> Result<std::result::Result<T, TestResult>> {
    let source_name = source.name;
    let label = test.label(source_name.as_deref());
    let built = isolating_panics(machine, |machine| {
        let root = (source.build_root)()?;
        if let Some(depth) = config.graph_dump {
            dump(
                test,
                source_name.as_deref(),
                &*root.node,
                depth,
                config,
                tmp_files_created,
            );
        }
        compile(&machine.tasks, root, &label)
    })?;
    Ok(match built {
        Ok(Ok(compiled)) => Ok(compiled),
        Ok(Err(error)) => Err(TestResult {
            display_name: label,
            outcome: outcome_of_error(&error),
        }),
        Err(panicked) => Err(TestResult {
            display_name: label,
            outcome: TestOutcome::Failed(panicked),
        }),
    })
}

/// Dumps the pre-expansion HirGraph into `tmp/` for `--graph`, before
/// compilation proceeds.
fn dump(
    test: &TestDef,
    source_name: Option<&str>,
    node: &dyn ErasedHirNode,
    depth: usize,
    config: &TestRunConfig,
    tmp_files_created: &mut HashSet<OsString>,
) {
    let dump_str = dump_graph(node, depth, config.graph_ignore);
    if dump_str.is_empty() {
        return;
    }
    // tmp is flat, so the file uses the flat spelling, not `label`'s path one.
    let file_name = format!("{}.mermaid", test.tmp_label(source_name));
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

/// One compiled source, mid-run: the things that stay fixed while it works
/// through the test's variants. `compiled` is what it compiled to, `name` what
/// tells it apart in the output, `role` whether it may write the shared
/// reference - all resolved once by `run_compared_source` and read, never
/// rebuilt, per variant.
pub(super) struct SourceRun<'a> {
    pub(super) test: &'a TestDef,
    pub(super) variants: &'a [ComparedVariant],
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

/// Compiles a compared source's built node, and checks what it outputs and
/// what its root takes suit `variants`. Its callees - the scenes it places,
/// its gated bodies - compile in tasks of their own, as the editor's do.
pub(crate) fn compile_source(
    tasks: &Tasks,
    test: &TestDef,
    variants: &[ComparedVariant],
    hir_node: Box<dyn ErasedHirNode>,
    label: &str,
) -> Result<CompiledSource> {
    let (output, table_header) = test_output(hir_node.as_ref())?;
    let (executable, signature) = compile_with_signature(tasks, hir_node, label)?;
    verify_variants_suit_the_source(test, variants, output, &signature)?;
    Ok(CompiledSource {
        executable,
        output,
        table_header,
        signature,
    })
}

/// The root's executable, and the signature of the arguments it takes, the
/// roles it reads included.
pub(crate) fn compile_with_signature(
    tasks: &Tasks,
    hir_node: Box<dyn ErasedHirNode>,
    label: &str,
) -> Result<(Arc<Executable>, RootSignature)> {
    let signature = RootSignature::of_root(hir_node.as_ref())?;
    let executable = tasks.run_and_wait(format!("Compile {label}"), |task| async move {
        Ok(
            compile_root(hir_node, CompileDebugOptions::current(), &task)
                .await?
                .executable,
        )
    })?;
    let signature = signature.with_roles_read_by(&executable);
    Ok((executable, signature))
}

/// What a test's graph produces, from the data type of its root node's output
/// pin as `compile_root` renders it - what its option holds, for one read back
/// (`held_outputs`) - and the CSV header of a Table. Read before expanding, so
/// nothing is compiled to find out.
fn test_output(node: &dyn ErasedHirNode) -> Result<(TestOutput, Vec<String>)> {
    let specs = node.output_pin_specs();
    let data_types = (specs.iter())
        .map(|spec| held_type(rendered_output_type(spec)?))
        .collect::<Result<Vec<_>>>()?;
    match (data_types.as_slice(), specs.as_slice()) {
        ([image], _) if is_image(image) => Ok((TestOutput::Image, Vec::new())),
        // An Event is snapshotted as the word it reads as (`text_of`).
        ([DataType::TEXT | DataType::EVENT], _) => Ok((TestOutput::Text, Vec::new())),
        (_, [spec]) if let Some(header) = table_header(spec) => Ok((TestOutput::Table, header)),
        _ => Err(user_error!(
            "a test's graph must output exactly one Image (snapshotted as a .png), one String or \
         Event (snapshotted as a .txt) or one Table or column (snapshotted as a .csv), or an \
         option of one, read back; this one outputs {data_types:?}. To snapshot a value that \
         is none of them, format it into text with a conversion node such as HirFloatToText."
        )),
    }
}

/// What an output of `data_type` holds: what its option holds, for an
/// optional one, else itself.
fn held_type(data_type: DataType) -> Result<DataType> {
    Ok(match data_type {
        DataType::Slot(SlotType::Leaf(leaf)) => DataType::Slot(SlotType::Leaf(LeafType::new(
            *leaf.value_type(),
            leaf.form().clone(),
            Wrappers {
                optional: false,
                ..leaf.wrappers()
            },
        )?)),
        DataType::Slot(SlotType::Bundle { bundle, .. }) => DataType::Slot(SlotType::Bundle {
            bundle,
            optional: false,
        }),
        DataType::Slot(function @ SlotType::Function(_)) => DataType::Slot(function),
        DataType::Plumbing { kind, .. } => DataType::Plumbing {
            kind,
            optional: false,
        },
        DataType::AnyImage { .. } => DataType::AnyImage { optional: false },
    })
}

/// Whether an output of `data_type` is an image, which a root renders at
/// its render size.
fn is_image(data_type: &DataType) -> bool {
    PinType::from(data_type.clone())
        .connection_into(&DataType::ANY_IMAGE.into())
        .is_some()
}

/// The CSV header of `output` when it is a Table, or an option of one, its
/// members' ids, or a column, its name; `None` otherwise.
pub(super) fn table_header(output: &OutputPinSpec) -> Option<Vec<String>> {
    let held = held_type(output.pin_type.data().ok()?.clone()).ok()?;
    let slot_type = held.as_slot()?;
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

/// A variant declaring what its source cannot use is a config error rather
/// than something to ignore: an SSIM tolerance where no image is compared,
/// sizes for its soak to cycle where the root reads no render size. (A
/// `render_size` in its `inputs` there, `TestArguments::resolve` refuses, as
/// any input the root does not take.)
fn verify_variants_suit_the_source(
    test: &TestDef,
    variants: &[ComparedVariant],
    output: TestOutput,
    signature: &RootSignature,
) -> Result<()> {
    let compares_an_image = match output {
        TestOutput::Image => true,
        TestOutput::Text | TestOutput::Table => false,
    };
    for (variant_index, compared) in variants.iter().enumerate() {
        let cycles_sizes = (compared.soak.as_ref()).is_some_and(|soak| !soak.sizes.is_empty());
        let declared: Vec<&str> = [
            (compared.ssim.is_some() && !compares_an_image).then_some("ssim"),
            (cycles_sizes && !signature.reads_render_size()).then_some("soak.sizes"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if declared.is_empty() {
            continue;
        }
        return Err(user_error!(
            "variant '{}' declares {}, which its source cannot use: an `ssim` only means \
             something for a test outputting an image, a soak's `sizes` for a root reading the \
             render size",
            test.display_name(variants, None, variant_index, None),
            declared.join(", "),
        )
        .fix("remove them from its config.json5"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::ir::HirReadBack;
    use slots::{Member, SlotId, Table, ValueType};

    /// A Table read back is an option of a Table, which the test reads as
    /// the Table it holds: snapshotted as a CSV headed by its columns.
    #[test]
    fn a_table_read_back_is_snapshotted_as_its_table() {
        let table = Table::new(
            vec![Member::deducing_role(
                SlotId::new("weight").unwrap(),
                SlotType::column_of(ValueType::Number),
            )],
            Vec::new(),
        )
        .unwrap();
        let read_back = HirReadBack::new(DataType::Slot(table.slot_type())).unwrap();
        let (output, header) = test_output(&read_back).unwrap();
        assert_eq!(output, TestOutput::Table);
        assert_eq!(header, ["weight"]);
    }

    /// A count read back is an option of an integer: no output a test reads.
    #[test]
    fn a_count_read_back_is_no_output_a_test_reads() {
        let read_back = HirReadBack::new(DataType::COUNT).unwrap();
        assert!(test_output(&read_back).is_err());
    }
}
