//! A checked test's run: its check drives the frames of each variant's
//! simulation itself and asserts on what the root gives, so nothing is
//! compared against a reference (`src/tests/README.md`, "Checked tests").

use super::TestRunConfig;
use super::outcome::{TestOutcome, TestResult, outcome_of_error};
use super::produced::step_and_render;
use super::table_csv::table_csv;
use super::variant::instantiate;
use crate::Result;
use crate::RunMode;
use crate::test_definition::{Authored, Check, TestDef};
use crate::test_inputs::{RootSignature, TestArguments};
use colored::Colorize;
use indicatif::ProgressBar;
use runtime::operations::prelude::Executable;
use runtime::{BufferData, CounterSnapshot, Data, Runtime, Simulation};
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use utils::{OptionExt, ResultExt, internal_error, user_error};

/// One compiled source of a checked test, what stays fixed across its variants.
pub(super) struct Checked<'a> {
    pub(super) test: &'a TestDef,
    pub(super) check: Check,
    pub(super) executable: &'a Arc<Executable>,
    pub(super) signature: &'a RootSignature,
    /// The name of each value the root gives (`output_names`).
    pub(super) names: &'a [String],
    pub(super) authored: &'a Authored,
    pub(super) source: Option<&'a str>,
}

/// Runs the check on the variant, and gives its result.
pub(super) fn run_checked_variant(
    runtime: &mut Runtime,
    checked: &Checked,
    variant_index: usize,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> TestResult {
    let test = checked.test;
    let display_name = test.display_name(checked.source, variant_index, None);
    if let Some(progress_bar) = &progress_bar {
        progress_bar.set_position(progress_bar.position() + 1);
        progress_bar.set_message(display_name.clone());
    }
    let preview = match config.run_mode {
        RunMode::Preview(_) => Some(Preview {
            tmp_dir: config.tmp_dir,
            tmp_file_stem: test.tmp_file_stem(checked.source, variant_index, None),
            tmp_files_created,
        }),
        RunMode::Compare | RunMode::UpdateRefs | RunMode::CreateMissingRefs => None,
    };
    let outcome = match run_check(runtime, checked, variant_index, preview) {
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
    checked: &Checked,
    variant_index: usize,
    preview: Option<Preview>,
) -> Result<()> {
    let variant = &checked.test.variants[variant_index];
    // What a check reads of the counters must not depend on the tests before.
    runtime.clear_caches();
    let simulation = instantiate(runtime, checked.executable, checked.authored)?;
    let inputs = TestArguments::resolve(
        &variant.inputs,
        checked.signature,
        Some(variant.render_size()?),
        variant.clock.clone(),
    )?;
    let mut run = CheckRun {
        runtime,
        simulation,
        inputs,
        names: checked.names,
        next_frame: 0,
        counted: None,
        preview,
    };
    (checked.check)(&mut run)
}

/// A checked test's simulation, which its check advances frame by frame.
pub struct CheckRun<'a> {
    runtime: &'a mut Runtime,
    simulation: Simulation,
    inputs: TestArguments,
    names: &'a [String],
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
        while self.next_frame < frame {
            let current = self.next_frame;
            step_and_render(
                self.runtime,
                &mut self.simulation,
                &self.inputs,
                current,
                None,
            )
            .with_context(|| format!("Failed on intermediate frame {current}"))?;
            self.next_frame += 1;
        }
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
        if outputs.len() != self.names.len() {
            return Err(internal_error!(
                "the root gave {} values, its outputs declare {}",
                outputs.len(),
                self.names.len()
            ));
        }
        let outputs = Outputs {
            named: self.names.iter().cloned().zip(outputs).collect(),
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
        let file_name = format!("{}-frame{frame}.csv", self.tmp_file_stem);
        let csv = table_csv(&header, columns)?;
        if let Err(error) = std::fs::write(self.tmp_dir.join(&file_name), csv) {
            eprintln!("{}: {error}", "WARNING".yellow());
            return Ok(());
        }
        self.tmp_files_created.insert(file_name.into());
        Ok(())
    }
}

/// What the root gave on a frame, each value by its name: a Table's columns
/// by their members' ids, any other output by its own name.
pub struct Outputs {
    named: Vec<(String, Data)>,
}

impl Outputs {
    pub fn get(&self, name: &str) -> Result<&Data> {
        (self.named.iter())
            .find(|(named, _)| named == name)
            .map(|(_, data)| data)
            .with_context(|| {
                let names: Vec<&str> = self.named.iter().map(|(name, _)| name.as_str()).collect();
                format!("the root gives no '{name}', only {}", names.join(", "))
            })
    }

    /// The column `name` of a Table the root gives.
    pub fn column(&self, name: &str) -> Result<&BufferData> {
        match self.get(name)? {
            Data::Buffer(column) => Ok(column),
            other => Err(user_error!(
                "'{name}' is no column, but a {}",
                <&'static str>::from(other)
            )),
        }
    }
}
