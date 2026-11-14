use super::TestRunConfig;
use super::outcome::describe;
use super::outcome::{PreviewOutcome, TestOutcome, TestResult};
use super::produced::{
    ComparisonSubject, Produced, compare_with_reference, inline_text, produce_up_to_target_frame,
    save_preview, save_reference,
};
use super::soak::run_soak;
use super::source::{ReferenceRole, SourceRun};
use crate::apply_variable_overrides::apply_variable_overrides;
use crate::compare_images::DEFAULT_SSIM;
use crate::reference_files::reference_is_usable;
use crate::test_definition::{TestOutput, Variant};
use crate::{PreviewSize, RunMode};
use crate::{Result, describe_error};
use indicatif::ProgressBar;
use runtime::operations::prelude::Module;
use runtime::{Counter, CounterSnapshot, Runtime, seeded_blackboard};
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::path::Path;
use strum::IntoEnumIterator;
use utils::ImageSize;
use utils::ResultExt;
use utils::user_error;
use values::prelude::*;
use variables::prelude::*;

/// Renders every frame of the variant, and returns their results.
pub(super) fn run_single_variant(
    runtime: &mut Runtime,
    source_run: &SourceRun,
    variant_index: usize,
    config: &TestRunConfig,
    progress_bar: &Option<ProgressBar>,
    tmp_files_created: &mut HashSet<OsString>,
) -> Vec<TestResult> {
    let SourceRun {
        test,
        module,
        name: source,
        role,
        output,
    } = *source_run;

    let variant = &test.variants[variant_index];
    let mut results = Vec::new();

    let failed = |frame: Option<u32>, message: String| TestResult {
        display_name: test.display_name(source, variant_index, frame),
        outcome: TestOutcome::Failed(message),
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

    let mut blackboard = match build_test_blackboard(module, variant) {
        Ok(blackboard) => blackboard,
        Err(error) => {
            results.push(failed(None, describe_error(&error)));
            return results;
        }
    };

    // A count, or what a soak watches grow, must not depend on what the
    // tests before left in the store.
    if !variant.counters.is_empty() || variant.soak.is_some() || config.print_counters {
        runtime.clear_caches();
    }
    // Each variant instantiates its own simulation, so no state - a feedback
    // ring, a switcher's scene - carries over from the variant before.
    let mut simulation = match runtime.instantiate(module.clone()) {
        Ok(simulation) => simulation,
        Err(error) => {
            results.push(failed(
                None,
                format!("Failed to instantiate: {}", describe_error(&error)),
            ));
            return results;
        }
    };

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

        // Only an image test has a render size. A text one has none at all, and a
        // node that reaches for it is an error rather than something handed a
        // made-up value.
        let render_size = match output {
            TestOutput::Image => match render_size(config, variant, &read_path) {
                Ok(render_size) => Some(render_size),
                Err(message) => {
                    results.push(failed(Some(target_frame), describe(&message)));
                    continue;
                }
            },
            TestOutput::Text => None,
        };

        if let Some(soak) = &variant.soak
            && let Err(message) = run_soak(
                runtime,
                &mut simulation,
                &mut blackboard,
                render_size,
                soak,
                &mut current_frame,
                target_frame,
            )
        {
            results.push(failed(Some(target_frame), describe(&message)));
            return results;
        }
        let (produced, counted) = match produce_up_to_target_frame(
            runtime,
            &mut simulation,
            &mut blackboard,
            render_size,
            &mut current_frame,
            target_frame,
        ) {
            Ok(out) => out,
            Err(message) => {
                results.push(failed(Some(target_frame), describe(&message)));
                return results;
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
                comparison_subject,
                tmp_files_created,
            ),
            RunMode::UpdateRefs | RunMode::CreateMissingRefs => {
                match save_reference(&produced, &write_path, output, config.verbose) {
                    Ok(()) => TestOutcome::ReferenceCreated,
                    Err(message) => TestOutcome::Failed(describe(&message)),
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

        if config.print_counters {
            println!("  {display_name}: {}", describe_counts(&counted));
        }
        // A preview is not checked; a failure keeps its own message.
        let outcome = match (&outcome, variant.counters.get(&target_frame)) {
            (TestOutcome::Preview(_) | TestOutcome::Failed(_), _) | (_, None) => outcome,
            (_, Some(expected)) => match verify_counts(expected, &counted) {
                Ok(()) => outcome,
                Err(message) => TestOutcome::Failed(describe(&message)),
            },
        };

        results.push(TestResult {
            display_name,
            outcome,
        });

        current_frame = target_frame + 1;
    }

    results
}

/// Errs naming each counter that differs from what the variant expects, and
/// the op kinds that counted it.
fn verify_counts(expected: &BTreeMap<Counter, u64>, counted: &CounterSnapshot) -> Result<()> {
    let differences: Vec<String> = expected
        .iter()
        .filter(|(counter, count)| counted.get(**counter) != **count)
        .map(|(counter, count)| {
            format!(
                "{} counted {}, expected {count}{}",
                <&str>::from(counter),
                counted.get(*counter),
                describe_op_kinds(counted, *counter)
            )
        })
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
        .map(|counter| {
            format!(
                "{} {}{}",
                <&str>::from(counter),
                counted.get(counter),
                describe_op_kinds(counted, counter)
            )
        })
        .collect();
    if counts.is_empty() {
        "nothing counted".to_owned()
    } else {
        counts.join(", ")
    }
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
        let (width, height) = image::image_dimensions(reference_path).with_context(|| {
            format!(
                "Failed to read the size of the override reference '{}'",
                reference_path.display()
            )
        })?;
        return ImageSize::new(width, height);
    }
    let declared = variant.render_size();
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

/// Locks Date/Time to fixed values so renders are deterministic, then applies
/// the variant's variable overrides.
pub(crate) fn build_test_blackboard(module: &Module, variant: &Variant) -> Result<Blackboard> {
    let mut blackboard = seeded_blackboard(module)?;
    blackboard.for_each_mut(&mut |_, named_variable| {
        if let ValueWithMetadata::Date(value, metadata) = &mut named_variable.value {
            *value = DateValue(glam::DVec4::new(
                2026.0, 1.0, 15.0, 43200.0, /* noon (12 * 3600) */
            ));
            metadata.auto_update = false;
        }
    });

    if !variant.variables.is_empty() {
        apply_variable_overrides(&mut blackboard, &variant.variables)
            .context("Failed to apply variable overrides")?;
    }

    Ok(blackboard)
}
