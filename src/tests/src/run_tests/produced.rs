use super::outcome::TestOutcome;
use super::table_csv::table_csv;
use crate::compare_images::compare_images;
use crate::reference_files::remove_reference_of_other_kind;
use crate::test_definition::TestOutput;
use crate::test_inputs::TestArguments;
use crate::{Result, describe_error};
use colored::Colorize;
use runtime::operations::prelude::DataType;
use runtime::{
    Await, CounterSnapshot, Data, EntryParameter, ImageData, OpProfiler, Runtime, Simulation,
};
use slots::prelude::*;
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::Path;
use utils::{ImageSize, OptionExt, ResultExt, internal_error, user_error};

/// One frame's worth of output, in whichever form its test produces.
pub(super) enum Produced {
    /// Carries the size it was rendered at, so no later step has to pair the
    /// image back up with a size that may or may not exist.
    Image {
        cpu_image: image::RgbaImage,
        rendered_size: ImageSize,
    },
    Text(String),
    /// A Table, as a CSV.
    Table(String),
}

/// Advance the simulation up to `target_frame` (stepping the intermediate
/// frames), then produce the target frame as its test's `output`, with what
/// the runtime counted making it - its readback left out, as from a graphics
/// debugger's capture of it when `capture`. A Table's CSV is headed by
/// `table_header`.
pub(super) fn produce_up_to_target_frame(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    inputs: &TestArguments,
    (output, table_header): (TestOutput, &[String]),
    current_frame: &mut u32,
    target_frame: u32,
    capture: bool,
) -> Result<(Produced, CounterSnapshot)> {
    step_frames_before(runtime, simulation, inputs, current_frame, target_frame)?;

    let frame_capture = capture
        .then(|| runtime.gpu().start_capture())
        .transpose()
        .context("capturing the frame")?;
    let before = runtime.counter_snapshot();
    let outputs = step_and_render(runtime, simulation, inputs, target_frame, None)?;
    let counted = runtime.counter_snapshot().since(&before);
    // Ended before the readback, which is not the frame's.
    if let Some(frame_capture) = frame_capture {
        frame_capture.end(runtime.gpu())?;
    }
    let outputs = held_outputs(outputs)?;
    let produced = match output {
        TestOutput::Image => {
            let render_size = inputs.render_size.internal_context(
                "an image test was run with no render size, though its root, fitted to it, reads it",
            )?;
            let image = match single_output(outputs)? {
                Some(Data::Image(image)) => image,
                Some(_) => return Err(internal_error!("Output node should produce an Image")),
                None => {
                    return Err(user_error!(
                        "the graph has no output node, so it produced nothing to snapshot"
                    ));
                }
            };
            verify_rendered_at(&image, render_size)?;
            let cpu_image = runtime
                .to_cpu_image_rgba8(&image)
                .context("Failed to get cpu data")?;
            Produced::Image {
                cpu_image,
                rendered_size: render_size,
            }
        }
        TestOutput::Text => Produced::Text(text_of(outputs)?),
        TestOutput::Table => Produced::Table(table_csv(table_header, outputs)?),
    };
    Ok((produced, counted))
}

/// The root's outputs, each holding an option read as what it holds: an
/// output read back (`HirReadBack`) holds nothing until its readback lands,
/// which a test awaits on every frame. So one holding nothing on a frame the
/// test reads is a failure, not a value to compare.
pub(super) fn held_outputs(outputs: Vec<Data>) -> Result<Vec<Data>> {
    outputs
        .into_iter()
        .map(|output| match output {
            Data::Option(Some(held)) => Ok(*held),
            Data::Option(None) => Err(user_error!(
                "an output of the root held nothing: its readback had not landed"
            )
            .fix(
                "output what the frame computes, read back: the test awaits each frame's readbacks",
            )),
            output => Ok(output),
        })
        .collect()
}

/// The one output a graph gave, `None` for none: a test compares one.
fn single_output(outputs: Vec<Data>) -> Result<Option<Data>> {
    match <[Data; 1]>::try_from(outputs) {
        Ok([output]) => Ok(Some(output)),
        Err(outputs) if outputs.is_empty() => Ok(None),
        Err(outputs) => Err(user_error!(
            "the graph has {} outputs, but a test compares one",
            outputs.len()
        )),
    }
}

/// The one String a text test's graph gave, or whether its Event fired this frame.
fn text_of(outputs: Vec<Data>) -> Result<String> {
    let output = single_output(outputs)?
        .context("the graph has no output node, so it produced nothing to snapshot")?;
    let Data::Value(value) = output else {
        return Err(internal_error!("Output node should produce a Value"));
    };
    match value {
        Value::Text(text) => Ok(text.0),
        Value::Event(event) => Ok(if event.triggered() {
            "triggered"
        } else {
            "untriggered"
        }
        .to_owned()),
        value => Err(user_error!(
            "expected the graph to output a String or an Event, got {:?} (its output pin said one)",
            DataType::of_value(&value)
        )),
    }
}

/// Steps the simulation on every frame from `current_frame` up to
/// `target_frame`, excluded, rendering none of them: nobody reads them, and a
/// render is a pure read of the simulation.
pub(super) fn step_frames_before(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    inputs: &TestArguments,
    current_frame: &mut u32,
    target_frame: u32,
) -> Result<()> {
    while *current_frame < target_frame {
        step(runtime, simulation, inputs, *current_frame, None)
            .with_context(|| format!("Failed on intermediate frame {current_frame}"))?;
        *current_frame += 1;
    }
    Ok(())
}

/// Steps the simulation on its `frame`th frame, then renders it, given
/// `inputs` as the root's arguments, and gives every output of the root as it
/// is, a Table's as its columns. A test shows only what is current, so it
/// evaluates in `Await`; its runtime keeps the inline spawner, which runs a
/// job at once: nothing is ever left pending (`into_done`).
pub(crate) fn step_and_render(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    inputs: &TestArguments,
    frame: u32,
    mut profiler: Option<&mut OpProfiler>,
) -> Result<Vec<Data>> {
    step(runtime, simulation, inputs, frame, profiler.as_deref_mut())?;
    let clock = inputs.clock_of(frame)?;
    let arguments = |parameter: EntryParameter<'_>| inputs.argument(parameter, frame, &clock);
    runtime
        .render::<Await>(simulation, &arguments, profiler)
        .and_then(|render| render.into_done())
        .context("Failed to render")
}

/// Steps the simulation on its `frame`th frame.
fn step(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    inputs: &TestArguments,
    frame: u32,
    profiler: Option<&mut OpProfiler>,
) -> Result<()> {
    let clock = inputs.clock_of(frame)?;
    let arguments = |parameter: EntryParameter<'_>| inputs.argument(parameter, frame, &clock);
    runtime
        .step::<Await>(simulation, &arguments, profiler)
        .and_then(|step| step.into_done())
        .context("Failed to step")?;
    Ok(())
}

/// The root's image is the size its driver asked for: what its fit to the
/// render size guarantees (`253-Root Fitted to the Render Size.md`).
fn verify_rendered_at(image: &ImageData, render_size: ImageSize) -> Result<()> {
    let size = image.size()?;
    if size != render_size {
        return Err(internal_error!(
            "the root rendered at {size:?}, not at the render size {render_size:?}: it was compiled without its fit"
        ));
    }
    Ok(())
}

pub(super) fn save_reference(
    produced: &Produced,
    reference_path: &Path,
    output: TestOutput,
    verbose: bool,
) -> Result<()> {
    utils::create_parent_folder(reference_path)?;
    produced
        .write_to(reference_path)
        .context("saving the reference")?;
    // A test that switched between an image, a string and a table leaves the
    // reference it used to write; this is the first moment we know which one
    // that is.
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
pub(super) fn save_preview(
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
            Produced::Table(_) => TestOutput::Table.extension(),
        }
    }

    fn write_to(&self, path: &Path) -> Result<()> {
        match self {
            Produced::Image { cpu_image, .. } => cpu_image
                .save(path)
                .with_context(|| format!("Failed to save image '{}'", path.display()))?,
            Produced::Text(text) | Produced::Table(text) => std::fs::write(path, text)
                .with_context(|| format!("Failed to save text '{}'", path.display()))?,
        }
        Ok(())
    }
}

/// A snapshot short enough to read in the run's output, indented so it reads as
/// part of the line above. `None` for a long one - it lives in `tmp/`, and dumping
/// it here would bury the failures around it.
pub(super) fn inline_text(text: &str) -> Option<String> {
    const MAX_LINES: usize = 5;
    const MAX_CHARACTERS: usize = 400;
    (text.lines().count() <= MAX_LINES && text.len() <= MAX_CHARACTERS).then(|| {
        text.lines()
            .map(|line| format!("      {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// What the produced frame is really being compared against, which is what a
/// mismatch *means*. Why the wording is built here rather than at print time, and
/// why only the write modes reach for the second variant: `158-Test Sources.md`.
#[derive(Clone, Copy)]
pub(super) enum ComparisonSubject<'a> {
    StoredReference,
    /// Another source of the same test wrote the reference seconds ago (see
    /// `ReferenceRole`), so a mismatch means the two sources disagree rather than
    /// that the reference went stale. `writer_name` is `None` only if a test
    /// builds several sources through `Source::only`.
    SourceThatJustWroteTheReference {
        writer_name: Option<&'a str>,
    },
}

impl ComparisonSubject<'_> {
    /// Turns "how the two differ" into the whole failure line.
    fn describe_mismatch(self, difference: String) -> String {
        match self {
            ComparisonSubject::StoredReference => difference,
            ComparisonSubject::SourceThatJustWroteTheReference { writer_name } => {
                let writer = match writer_name {
                    Some(name) => format!("source '{name}'"),
                    None => "this test's first source".to_owned(),
                };
                format!(
                    "this test's sources disagree - {difference} when compared against {writer}, which just wrote the shared reference. Every source of a test must render the same image, so one of them is wrong (or they belong to two separate tests). In tmp/, '-new' is this source's render and '-reference' is what {writer} produced."
                )
            }
        }
    }
}

pub(super) fn compare_with_reference(
    produced: &Produced,
    reference_path: &Path,
    tmp_dir: &Path,
    tmp_file_stem: &str,
    min_ssim: f64,
    subject: ComparisonSubject<'_>,
    tmp_files_created: &mut HashSet<OsString>,
) -> TestOutcome {
    // What we produced, saved under `-new`. Written whatever happens next, so a
    // missing reference still leaves the render to look at - it is the one failure
    // with nothing to compare against, and re-running in `--preview` just to see it
    // would render it a second time.
    let dump_produced = |tmp_files_created: &mut HashSet<OsString>| -> Result<()> {
        let new_name = format!("{tmp_file_stem}-new.{}", produced.extension());
        produced.write_to(&tmp_dir.join(&new_name))?;
        tmp_files_created.insert(new_name.into());
        Ok(())
    };

    let failure = match produced {
        Produced::Image { cpu_image, .. } => {
            let reference_image = match image::open(reference_path) {
                Ok(image) => image,
                Err(_) => return missing_reference(dump_produced(tmp_files_created)),
            };
            let comparison = match compare_images(cpu_image, &reference_image.to_rgba8(), min_ssim)
            {
                Ok(comparison) => comparison,
                Err(message) => return TestOutcome::Failed(describe_error(&message)),
            };
            if comparison.passed {
                return TestOutcome::Passed {
                    ssim: Some(comparison.ssim),
                };
            }
            format!("SSIM {:.3}", comparison.ssim)
        }
        Produced::Text(text) | Produced::Table(text) => {
            let Ok(reference_text) = std::fs::read_to_string(reference_path) else {
                return missing_reference(dump_produced(tmp_files_created));
            };
            // Exact: text has no tolerance to spend, and a graph that formats its
            // own output has already made every rounding choice there is to make,
            // as has the table's cell spelling (`table_csv`).
            if *text == reference_text {
                return TestOutcome::Passed { ssim: None };
            }
            text_difference(text, &reference_text)
        }
    };

    // Copy the reference beside what we produced, so the two can be diffed - and so
    // a failure is findable by browsing `tmp/`.
    if let Err(e) = dump_produced(tmp_files_created) {
        return TestOutcome::Failed(describe_error(&e));
    }
    let reference_copy_name = format!("{tmp_file_stem}-reference.{}", produced.extension());
    let reference_copy_path = tmp_dir.join(&reference_copy_name);
    if let Err(e) = std::fs::copy(reference_path, &reference_copy_path) {
        return TestOutcome::Failed(format!(
            "Failed to copy the reference to '{}': {e}",
            reference_copy_path.display()
        ));
    }
    tmp_files_created.insert(reference_copy_name.into());

    TestOutcome::Failed(subject.describe_mismatch(failure))
}

/// A failed dump outranks the missing reference: there is no point pointing the dev
/// at `tmp/` for a render that never landed there.
fn missing_reference(dump: Result<()>) -> TestOutcome {
    match dump {
        Ok(()) => TestOutcome::MissingReference,
        Err(e) => TestOutcome::Failed(describe_error(&e)),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Data {
        Data::Value(Value::Text(TextValue(text.to_owned())))
    }

    fn texts(outputs: &[Data]) -> Vec<&str> {
        (outputs.iter())
            .map(|output| match output {
                Data::Value(Value::Text(text)) => text.0.as_str(),
                other => panic!("not a text: {other:?}"),
            })
            .collect()
    }

    /// What an option holds is read as the output, beside the outputs
    /// holding no option.
    #[test]
    fn an_option_holding_a_value_is_read_as_it() {
        let held = held_outputs(vec![
            Data::Option(Some(Box::new(text("read back")))),
            text("plain"),
        ])
        .unwrap();
        assert_eq!(texts(&held), ["read back", "plain"]);
    }

    /// A readback that had not landed on a frame the test reads fails it,
    /// rather than giving nothing to compare.
    #[test]
    fn an_option_holding_nothing_is_a_failure() {
        assert!(held_outputs(vec![text("plain"), Data::Option(None)]).is_err());
    }
}
