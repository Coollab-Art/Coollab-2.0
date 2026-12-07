//! A checked test's run: its check drives the frames of each variant's
//! simulation itself and asserts on what the root gives, so nothing is
//! compared against a reference (`src/tests/README.md`, "Checked tests";
//! `334-Checked Tests.md`).

use super::outcome::{TestOutcome, TestResult, outcome_of_error};
use super::produced::{Produced, held_outputs, save_preview, step_and_render, step_frames_before};
use super::source::{build_and_compile, compile_with_signature, table_header};
use super::table_csv::table_csv;
use super::variant::instantiate;
use super::{Machine, TestRunConfig, run_variant_isolating_panics};
use crate::Result;
use crate::RunMode;
use crate::test_definition::{Authored, Check, Source, TestDef, Variant};
use crate::test_inputs::{RootSignature, TestArguments};
use compiler::hir_graph::ErasedHirNode;
use indicatif::ProgressBar;
use runtime::operations::prelude::Executable;
use runtime::{BufferData, CounterSnapshot, Data, Runtime, Simulation};
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use utils::{OptionExt, ResultExt, internal_error, user_error};

/// Compiles the source's root, then runs the check on every variant, and
/// gives their results. Errs only when the run cannot go on.
#[expect(
    clippy::too_many_arguments,
    reason = "what the source is beside the run's context, as `run_compared_source` takes them"
)]
pub(super) fn run_checked_source(
    machine: &mut Machine,
    test: &TestDef,
    check: Check,
    variants: &[Variant],
    source: Source,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> Result<Vec<TestResult>> {
    let source_name = source.name.clone();
    let built = build_and_compile(
        machine,
        test,
        source,
        config,
        tmp_files_created,
        |tasks, root, label| {
            let output_names = output_names(root.node.as_ref());
            let (executable, signature) = compile_with_signature(tasks, root.node, label)?;
            Ok((executable, signature, output_names, root.authored))
        },
    )?;
    let (executable, signature, output_names, authored) = match built {
        Ok(built) => built,
        Err(result) => return Ok(vec![result]),
    };
    let checked_source = CheckedSource {
        test,
        check,
        variants,
        executable: &executable,
        signature: &signature,
        output_names: &output_names,
        authored: &authored,
        source: source_name.as_deref(),
    };
    let mut results = Vec::new();
    for variant_index in 0..variants.len() {
        let variant_results = run_variant_isolating_panics(
            machine,
            || test.display_name(variants, source_name.as_deref(), variant_index, None),
            |machine, results| {
                results.push(run_checked_variant(
                    &mut machine.runtime,
                    &checked_source,
                    variant_index,
                    config,
                    progress_bar,
                    tmp_files_created,
                ));
            },
        )?;
        results.extend(variant_results);
    }
    Ok(results)
}

/// One compiled source of a checked test, what stays fixed across its variants.
struct CheckedSource<'a> {
    test: &'a TestDef,
    check: Check,
    variants: &'a [Variant],
    executable: &'a Arc<Executable>,
    signature: &'a RootSignature,
    /// The name of each value the root gives (`output_names`).
    output_names: &'a [String],
    authored: &'a Authored,
    source: Option<&'a str>,
}

/// The name of each value the root gives, in the order a render gives them: a
/// Table's columns - a Table read back's too - by their members' ids, any
/// other output by its own name.
fn output_names(node: &dyn ErasedHirNode) -> Vec<String> {
    (node.output_pin_specs().iter())
        .flat_map(|spec| table_header(spec).unwrap_or_else(|| vec![spec.name.clone()]))
        .collect()
}

fn run_checked_variant(
    runtime: &mut Runtime,
    checked_source: &CheckedSource,
    variant_index: usize,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> TestResult {
    let CheckedSource {
        test,
        variants,
        source,
        ..
    } = *checked_source;
    let display_name = test.display_name(variants, source, variant_index, None);
    if let Some(progress_bar) = &progress_bar {
        progress_bar.set_position(progress_bar.position() + 1);
        progress_bar.set_message(display_name.clone());
    }
    let preview = match config.run_mode {
        RunMode::Preview(_) => Some(Preview {
            tmp_dir: config.tmp_dir,
            tmp_file_stem: test.tmp_file_stem(variants, source, variant_index, None),
            tmp_files_created,
        }),
        RunMode::Compare | RunMode::UpdateRefs | RunMode::CreateMissingRefs => None,
    };
    let outcome = match run_check(runtime, checked_source, variant_index, preview) {
        Ok(()) => TestOutcome::Passed { ssim: None },
        Err(error) => outcome_of_error(&error),
    };
    TestResult {
        display_name,
        outcome,
    }
}

fn run_check(
    runtime: &mut Runtime,
    checked_source: &CheckedSource,
    variant_index: usize,
    preview: Option<Preview>,
) -> Result<()> {
    let variant = &checked_source.variants[variant_index];
    let simulation = instantiate(runtime, checked_source.executable, checked_source.authored)?;
    // Only a root reading the render size has one (`TestArguments::render_size`).
    let render_size = (checked_source.signature.reads_render_size())
        .then(|| variant.render_size())
        .transpose()?;
    let inputs = TestArguments::resolve(
        &variant.inputs,
        checked_source.signature,
        render_size,
        variant.clock.clone(),
    )?;
    let mut run = CheckRun {
        runtime,
        simulation,
        inputs,
        output_names: checked_source.output_names,
        next_frame: 0,
        counted: None,
        preview,
    };
    (checked_source.check)(&mut run)
}

/// A checked test's simulation, which its check advances frame by frame.
pub struct CheckRun<'a> {
    runtime: &'a mut Runtime,
    simulation: Simulation,
    inputs: TestArguments,
    output_names: &'a [String],
    next_frame: u32,
    /// What the runtime counted making the last frame advanced to.
    counted: Option<CounterSnapshot>,
    preview: Option<Preview<'a>>,
}

/// Where a `--preview` run writes what each frame gave.
struct Preview<'a> {
    tmp_dir: &'a Path,
    tmp_file_stem: String,
    tmp_files_created: &'a mut HashSet<OsString>,
}

impl CheckRun<'_> {
    /// Runs every frame up to `frame`, and gives what the root gave on it, an
    /// output read back as what it holds (`held_outputs`). A frame comes after
    /// the last one advanced to: time only moves forward.
    pub fn advance_to(&mut self, frame: u32) -> Result<Outputs> {
        if frame < self.next_frame {
            return Err(user_error!(
                "a check advanced to frame {frame}, but frame {} already ran",
                self.next_frame - 1
            )
            .fix("advance to the frames in increasing order"));
        }
        step_frames_before(
            self.runtime,
            &mut self.simulation,
            &self.inputs,
            &mut self.next_frame,
            frame,
        )?;
        let before = self.runtime.counter_snapshot();
        let outputs = step_and_render(
            self.runtime,
            &mut self.simulation,
            &self.inputs,
            frame,
            None,
        )
        .and_then(held_outputs)
        .with_context(|| format!("Failed on frame {frame}"))?;
        self.counted = Some(self.runtime.counter_snapshot().since(&before));
        self.next_frame = frame + 1;
        if outputs.len() != self.output_names.len() {
            return Err(internal_error!(
                "the root gave {} values, its outputs declare {}",
                outputs.len(),
                self.output_names.len()
            ));
        }
        let outputs = Outputs {
            named: self.output_names.iter().cloned().zip(outputs).collect(),
        };
        if let Some(preview) = &mut self.preview {
            preview.write(frame, &outputs)?;
        }
        Ok(outputs)
    }

    /// What the runtime counted making the last frame advanced to.
    pub fn counted(&self) -> Result<&CounterSnapshot> {
        (self.counted.as_ref()).context("a check read the counters before advancing to a frame")
    }
}

impl Preview<'_> {
    /// Writes the columns the root gave on `frame` as a CSV, to look at what
    /// the check asserts on.
    fn write(&mut self, frame: u32, outputs: &Outputs) -> Result<()> {
        let (header, columns): (Vec<String>, Vec<Data>) = (outputs.named.iter())
            .filter(|(_, data)| matches!(data, Data::Buffer(_)))
            .map(|(name, data)| (name.clone(), data.clone()))
            .unzip();
        if columns.is_empty() {
            return Ok(());
        }
        save_preview(
            &Produced::Table(table_csv(&header, columns)?),
            self.tmp_dir,
            &format!("{}-frame{frame}", self.tmp_file_stem),
            self.tmp_files_created,
        );
        Ok(())
    }
}

/// What the root gave on a frame, each value by its name: a Table's columns
/// by their members' ids, any other output by its own name.
pub struct Outputs {
    named: Vec<(String, Data)>,
}

impl Outputs {
    /// The column `name` of a Table the root gives. A name the root does not
    /// give, or gives as no column, is a bug in the check, not a failed bound.
    pub fn column(&self, name: &str) -> Result<&BufferData> {
        let data = (self.named.iter())
            .find(|(named, _)| named == name)
            .map(|(_, data)| data)
            .with_internal_context(|| {
                let names: Vec<&str> = self.named.iter().map(|(name, _)| name.as_str()).collect();
                format!("the root gives no '{name}', only {}", names.join(", "))
            })?;
        match data {
            Data::Buffer(column) => Ok(column),
            other => Err(internal_error!(
                "'{name}' is no column, but a {}",
                <&'static str>::from(other)
            )),
        }
    }
}
