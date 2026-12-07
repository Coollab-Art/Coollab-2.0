use super::TestRunConfig;
use super::outcome::outcome_of_error;
use super::outcome::{PreviewOutcome, TestOutcome, TestResult};
use super::produced::{
    ComparisonSubject, Produced, compare_with_reference, inline_text, produce_up_to_target_frame,
    save_preview, save_reference,
};
use super::soak::{Soaked, run_soak};
use super::source::{CompiledSource, ReferenceRole, SourceRun};
use crate::compare_images::DEFAULT_SSIM;
use crate::reference_files::reference_is_usable;
use crate::test_definition::{Authored, TestOutput, Variant};
use crate::test_inputs::TestArguments;
use crate::{PreviewSize, RunMode};
use crate::{Result, describe_error};
use indicatif::ProgressBar;
use runtime::operations::prelude::Executable;
use runtime::{Counter, CounterSnapshot, Runtime, SetOutcome, Simulation, WriteOrigin};
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use strum::IntoEnumIterator;
use utils::ImageSize;
use utils::ResultExt;
use utils::{internal_error, user_error};

/// Renders every frame of the variant, and pushes their results into
/// `results`, as each is known: a panic keeps those before it.
pub(super) fn run_single_variant(
    runtime: &mut Runtime,
    source_run: &SourceRun,
    variant_index: usize,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
    results: &mut Vec<TestResult>,
) {
    let SourceRun {
        test,
        variants,
        compiled,
        authored,
        name: source,
        role,
    } = *source_run;
    let CompiledSource {
        executable,
        output,
        table_header,
        signature,
    } = compiled;
    let output = *output;

    let compared = &variants[variant_index];
    let variant = &compared.variant;

    let frame_result = |frame: Option<u32>, outcome: TestOutcome| TestResult {
        display_name: test.display_name(variants, source, variant_index, frame),
        outcome,
    };

    // Writing the shared reference is the first source's job alone, so for every
    // other one a write mode becomes a comparison against what it just wrote - and
    // that comparison is between two sources, which is what its failure must say.
    let (run_mode, comparison_subject) = match role {
        ReferenceRole::Writer => (config.run_mode, ComparisonSubject::StoredReference),
        ReferenceRole::Reader { writer_name } => match config.run_mode {
            RunMode::UpdateRefs | RunMode::CreateMissingRefs => (
                RunMode::Compare,
                ComparisonSubject::SourceThatJustWroteTheReference { writer_name },
            ),
            RunMode::Compare | RunMode::Preview(_) => {
                (config.run_mode, ComparisonSubject::StoredReference)
            }
        },
    };

    // A count, or what a soak watches grow, must not depend on what the
    // tests before left in the store.
    if !compared.counters.is_empty() || compared.soak.is_some() || config.print_counters {
        runtime.clear_caches();
    }
    // Each variant instantiates its own simulation, so no state - a feedback
    // ring, a switcher's scene - carries over from the variant before.
    let mut simulation = match instantiate(runtime, executable, authored) {
        Ok(simulation) => simulation,
        Err(error) => {
            results.push(frame_result(None, outcome_of_error(&error)));
            return;
        }
    };

    // Sort frames so we can render them in order, only advancing forward.
    let mut sorted_frames = compared.frames.clone();
    sorted_frames.sort();

    let mut current_frame: u32 = 0;

    for &target_frame in &sorted_frames {
        let display_name = test.display_name(variants, source, variant_index, Some(target_frame));
        if let Some(progress_bar) = &progress_bar {
            progress_bar.set_position(progress_bar.position() + 1);
            progress_bar.set_message(display_name.clone());
        }
        let reference_path = test.ref_file_path(variants, variant_index, target_frame, output);
        let read_path = config.reference_dir_to_read().join(&reference_path);
        let write_path = config.reference_dir.join(&reference_path);

        // `--create-refs` fills in the blanks and touches nothing else, so a frame
        // that already has a usable reference is skipped for *every* source, not
        // just the writer: a reader compared here would be graded against a
        // reference this run never wrote. Usable rather than merely present, so a
        // corrupt one can be regenerated at all. Both halves: `158-Test Sources.md`.
        if config.run_mode == RunMode::CreateMissingRefs && reference_is_usable(&write_path, output)
        {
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

        // Only a root reading the render size has one: what renders an image,
        // or reads its size. One that reads none is given none, and a variant
        // naming one is an error (`TestArguments::resolve`) rather than
        // something ignored.
        let render_size = match signature
            .reads_render_size()
            .then(|| render_size(config, variant, output, &read_path))
            .transpose()
        {
            Ok(render_size) => render_size,
            Err(message) => {
                results.push(frame_result(Some(target_frame), outcome_of_error(&message)));
                continue;
            }
        };

        let inputs = match TestArguments::resolve(
            &variant.inputs,
            signature,
            render_size,
            variant.clock.clone(),
        ) {
            Ok(inputs) => inputs,
            Err(message) => {
                results.push(frame_result(Some(target_frame), outcome_of_error(&message)));
                return;
            }
        };
        let inputs = match &compared.soak {
            None => inputs,
            Some(soak) => {
                let soaked = Soaked {
                    soak,
                    variant,
                    signature,
                    inputs: &inputs,
                };
                match run_soak(
                    runtime,
                    &mut simulation,
                    &soaked,
                    &mut current_frame,
                    target_frame,
                ) {
                    Ok(inputs) => inputs,
                    Err(message) => {
                        results.push(frame_result(Some(target_frame), outcome_of_error(&message)));
                        return;
                    }
                }
            }
        };
        let (produced, counted) = match produce_up_to_target_frame(
            runtime,
            &mut simulation,
            &inputs,
            (output, table_header),
            &mut current_frame,
            target_frame,
            config.capture,
        ) {
            Ok(out) => out,
            Err(message) => {
                results.push(frame_result(Some(target_frame), outcome_of_error(&message)));
                return;
            }
        };

        let tmp_file_stem = test.tmp_file_stem(variants, source, variant_index, Some(target_frame));
        let outcome = match run_mode {
            RunMode::Compare => compare_with_reference(
                &produced,
                &read_path,
                config.tmp_dir,
                &tmp_file_stem,
                compared.ssim.unwrap_or(DEFAULT_SSIM),
                comparison_subject,
                tmp_files_created,
            ),
            RunMode::UpdateRefs | RunMode::CreateMissingRefs => {
                match save_reference(&produced, &write_path, output, config.verbose) {
                    Ok(()) => TestOutcome::ReferenceCreated,
                    Err(message) => TestOutcome::Failed(describe_error(&message)),
                }
            }
            RunMode::Preview(_) => {
                save_preview(&produced, config.tmp_dir, &tmp_file_stem, tmp_files_created);
                TestOutcome::Preview(match &produced {
                    Produced::Image { rendered_size, .. } => PreviewOutcome::Image {
                        rendered_size: *rendered_size,
                    },
                    Produced::Text(text) | Produced::Table(text) => {
                        PreviewOutcome::Text(inline_text(text))
                    }
                })
            }
        };

        if config.print_counters {
            println!("  {display_name}: {}", describe_counts(&counted));
        }
        // A preview is not checked; a failure keeps its own message.
        let outcome = match (&outcome, compared.counters.get(&target_frame)) {
            (TestOutcome::Preview(_) | TestOutcome::Failed(_) | TestOutcome::Skipped(_), _)
            | (_, None) => outcome,
            (_, Some(expected)) => match verify_counts(expected, &counted) {
                Ok(()) => outcome,
                Err(message) => TestOutcome::Failed(describe_error(&message)),
            },
        };

        results.push(TestResult {
            display_name,
            outcome,
        });

        current_frame = target_frame + 1;
    }
}

/// Errs naming each counter that differs from what the variant expects, and
/// the op kinds that counted it.
fn verify_counts(expected: &BTreeMap<Counter, u64>, counted: &CounterSnapshot) -> Result<()> {
    let differences: Vec<String> = expected
        .iter()
        .filter(|(counter, count)| counted.get(**counter) != **count)
        .map(|(counter, count)| format!("{}, expected {count}", describe_count(counted, *counter)))
        .collect();
    if differences.is_empty() {
        return Ok(());
    }
    Err(user_error!("{}", differences.join("; ")).fix(
        "if the change is deliberate, update the variant's `counters` in its config.json5 (`--print-counters` shows them)",
    ))
}

/// Every counter the frame counted, with the op kinds that did.
fn describe_counts(counted: &CounterSnapshot) -> String {
    let counts: Vec<String> = Counter::iter()
        .filter(|counter| counted.get(*counter) > 0)
        .map(|counter| describe_count(counted, counter))
        .collect();
    if counts.is_empty() {
        "nothing counted".to_owned()
    } else {
        counts.join(", ")
    }
}

/// `TextureCopies 2 (Render Pass 2)`.
fn describe_count(counted: &CounterSnapshot, counter: Counter) -> String {
    format!(
        "{} {}{}",
        <&str>::from(counter),
        counted.get(counter),
        describe_op_kinds(counted, counter)
    )
}

/// ` (Render Pass 2, Compute Pass 1)`, or nothing when no op kind counted it.
fn describe_op_kinds(counted: &CounterSnapshot, counter: Counter) -> String {
    let kinds: Vec<String> = counted
        .by_op_kind(counter)
        .iter()
        .map(|(kind, count)| format!("{} {count}", <&str>::from(kind)))
        .collect();
    if kinds.is_empty() {
        String::new()
    } else {
        format!(" ({})", kinds.join(", "))
    }
}

/// Size to render one frame at, for a root reading the render size. An override run
/// follows the reference it is about to be compared against, because a foreign set was rendered at its own resolutions -
/// which is what frees the tests themselves from declaring one (see
/// `152-Model Reference Sets.md`). Otherwise `--preview` wins when it named a size,
/// else the variant's own.
fn render_size(
    config: &TestRunConfig,
    variant: &Variant,
    output: TestOutput,
    reference_path: &Path,
) -> Result<ImageSize> {
    // Only an image reference has a size to render at: a text or a Table
    // reading the render size takes the variant's.
    let reference_is_an_image = match output {
        TestOutput::Image => true,
        TestOutput::Text | TestOutput::Table => false,
    };
    if config.refs_override.is_some() && reference_is_an_image {
        // The caller has already established that the file exists, so a failure here
        // is a damaged PNG, not a reference we simply don't have.
        let (width, height) = image::image_dimensions(reference_path).with_context(|| {
            format!(
                "Failed to read the size of the override reference '{}'",
                reference_path.display()
            )
        })?;
        return ImageSize::new(width, height);
    }
    let declared = variant.render_size()?;
    Ok(match config.run_mode {
        RunMode::Preview(PreviewSize::Resolution(size)) => size,
        RunMode::Preview(PreviewSize::Scale(scale)) => ImageSize::new_clamped(
            (declared.width() as f32 * scale).round() as u32,
            (declared.height() as f32 * scale).round() as u32,
        ),
        RunMode::Preview(PreviewSize::Unspecified)
        | RunMode::Compare
        | RunMode::UpdateRefs
        | RunMode::CreateMissingRefs => declared,
    })
}

/// A simulation of `executable`, `authored` written into it: each variant runs
/// its own, so no state - a feedback ring, a switcher's scene - carries over
/// from the variant before.
pub(crate) fn instantiate(
    runtime: &Runtime,
    executable: &Arc<Executable>,
    authored: &Authored,
) -> Result<Simulation> {
    let mut simulation = runtime
        .instantiate(executable.clone())
        .context("Failed to instantiate")?;
    *simulation.tables_mut() = authored.tables.clone();
    for (key, value) in &authored.values {
        let outcome = simulation
            .values_mut()
            .set(key.clone(), value.clone(), WriteOrigin::Document)
            .with_context(|| format!("writing the value {key}"))?;
        match outcome {
            SetOutcome::Queued | SetOutcome::Ignored => {}
            SetOutcome::TypeChanged => {
                return Err(internal_error!(
                    "the value {key} is set to a {}, which its entry does not take",
                    value.variant_name()
                ));
            }
        }
    }
    Ok(simulation)
}
