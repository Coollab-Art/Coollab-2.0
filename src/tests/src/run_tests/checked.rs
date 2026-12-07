//! A checked test's run: its check drives the frames of each variant's
//! simulation itself and asserts on what the root gives, so nothing is
//! compared against a reference (`src/tests/README.md`, "Checked tests";
//! `334-Checked Tests.md`).

use super::outcome::{TestOutcome, TestResult, outcome_of_error};
use super::produced::{Produced, save_preview, step_and_render, step_frames_before};
use super::source::{compile_with_signature, is_image, table_header};
use super::table_csv::table_csv;
use super::variant::instantiate;
use super::{Machine, TestRunConfig};
use crate::Result;
use crate::RunMode;
use crate::test_definition::{Authored, Check, Root, TestDef};
use crate::test_inputs::{RootSignature, TestArguments};
use compiler::hir_graph::ErasedHirNode;
use compiler::rendered_output_type;
use indicatif::ProgressBar;
use runtime::operations::prelude::Executable;
use runtime::{BufferData, CounterSnapshot, Data, Runtime, Simulation};
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use utils::{OptionExt, ResultExt, internal_error, user_error};

/// Compiles the source's root, then runs the check on every variant, and
/// gives their results.
#[expect(
    clippy::too_many_arguments,
    reason = "what the source is beside the run's context, as `run_single_source` takes them"
)]
pub(super) fn run_checked_source(
    machine: &mut Machine,
    test: &TestDef,
    check: Check,
    root: Root,
    source: Option<&str>,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> Vec<TestResult> {
    let label = test.label(source);
    let compiled = verify_variants_suit_a_check(test).and_then(|()| {
        let output_names = output_names(root.node.as_ref());
        let renders_an_image = renders_an_image(root.node.as_ref())?;
        let (executable, signature) = compile_with_signature(&machine.tasks, root.node, &label)?;
        Ok((executable, signature, output_names, renders_an_image))
    });
    let (executable, signature, output_names, renders_an_image) = match compiled {
        Ok(compiled) => compiled,
        Err(error) => {
            return vec![TestResult {
                display_name: label,
                outcome: outcome_of_error(&error),
            }];
        }
    };
    let checked_source = CheckedSource {
        test,
        check,
        executable: &executable,
        signature: &signature,
        output_names: &output_names,
        renders_an_image,
        authored: &root.authored,
        source,
    };
    (0..test.variants.len())
        .map(|variant_index| {
            run_checked_variant(
                &mut machine.runtime,
                &checked_source,
                variant_index,
                config,
                progress_bar,
                tmp_files_created,
            )
        })
        .collect()
}

/// One compiled source of a checked test, what stays fixed across its variants.
struct CheckedSource<'a> {
    test: &'a TestDef,
    check: Check,
    executable: &'a Arc<Executable>,
    signature: &'a RootSignature,
    /// The name of each value the root gives (`output_names`).
    output_names: &'a [String],
    /// Whether one of the root's outputs is an image, so that it renders at
    /// a render size: a root giving none has none, and a HirNode reaching
    /// for it is an error rather than something handed a made-up value.
    renders_an_image: bool,
    authored: &'a Authored,
    source: Option<&'a str>,
}

/// A checked test compares nothing and chooses its frames itself, so a variant
/// declaring what only a comparison reads is a config error rather than
/// something to ignore.
fn verify_variants_suit_a_check(test: &TestDef) -> Result<()> {
    for (variant_index, variant) in test.variants.iter().enumerate() {
        let declared = variant.compare_only_keys_declared();
        if declared.is_empty() {
            continue;
        }
        return Err(user_error!(
            "variant '{}' of a checked test declares {}, which only a compared test reads",
            test.display_name(None, variant_index, None),
            declared.join(", ")
        )
        .fix("remove them from its config.json5: the check runs the frames it asserts on, and reads what the runtime counted itself (`CheckRun::counted`)"));
    }
    Ok(())
}

/// The name of each value the root gives, in the order a render gives them: a
/// Table's columns by their members' ids, any other output by its own name.
fn output_names(node: &dyn ErasedHirNode) -> Vec<String> {
    (node.output_pin_specs().iter())
        .flat_map(|spec| table_header(spec).unwrap_or_else(|| vec![spec.name.clone()]))
        .collect()
}

/// Whether one of the root's outputs is an image, as `compile_root` renders it.
fn renders_an_image(node: &dyn ErasedHirNode) -> Result<bool> {
    let data_types = (node.output_pin_specs().iter())
        .map(rendered_output_type)
        .collect::<Result<Vec<_>>>()?;
    Ok(data_types.iter().any(is_image))
}

fn run_checked_variant(
    runtime: &mut Runtime,
    checked_source: &CheckedSource,
    variant_index: usize,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> TestResult {
    let test = checked_source.test;
    let display_name = test.display_name(checked_source.source, variant_index, None);
    if let Some(progress_bar) = &progress_bar {
        progress_bar.set_position(progress_bar.position() + 1);
        progress_bar.set_message(display_name.clone());
    }
    let preview = match config.run_mode {
        RunMode::Preview(_) => Some(Preview {
            tmp_dir: config.tmp_dir,
            tmp_file_stem: test.tmp_file_stem(checked_source.source, variant_index, None),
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
    let variant = &checked_source.test.variants[variant_index];
    let simulation = instantiate(runtime, checked_source.executable, checked_source.authored)?;
    let render_size = (checked_source.renders_an_image)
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
    /// Runs every frame up to `frame`, and gives what the root gave on it. A
    /// frame comes after the last one advanced to: time only moves forward.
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
