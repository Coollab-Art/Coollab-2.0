use super::TestRunConfig;
use super::outcome::describe;
use super::outcome::{PreviewOutcome, TestOutcome, TestResult};
use super::produced::{
    ComparisonSubject, Produced, compare_with_reference, inline_text, produce_up_to_target_frame,
    save_preview, save_reference,
};
use super::source::{ReferenceRole, SourceRun};
use super::timing::VariantTiming;
use crate::apply_variable_overrides::apply_variable_overrides;
use crate::compare_images::DEFAULT_SSIM;
use crate::reference_files::reference_is_usable;
use crate::test_definition::{TestOutput, Variant};
use crate::{PreviewSize, RunMode};
use crate::{Result, describe_error};
use indicatif::ProgressBar;
use runtime::operations::prelude::RtFunctionDesc;
use runtime::{Runtime, register_system_variables};
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, Instant};
use utils::ImageSize;
use utils::ResultExt;
use values::prelude::*;
use variables::prelude::*;

/// Returns its frame results and what the variant cost. The timing is only populated
/// in benchmark mode; outside it every duration stays `ZERO` and the caller drops
/// the whole `TestTiming`.
pub(super) fn run_single_variant(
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

    // Each variant simulates the function afresh, so no state - a feedback
    // ring, a switcher's scene - carries over from the variant before. In
    // benchmark mode the GPU caches go too, so each test starts fair.
    if config.benchmark {
        runtime.clear_gpu_caches();
    }

    let instantiate_start = config.benchmark.then(Instant::now);

    let mut blackboard = match build_test_blackboard(desc, variant) {
        Ok(b) => b,
        Err(e) => {
            results.push(failed(None, describe_error(&e)));
            return (results, timing);
        }
    };

    let mut simulation = match runtime.instantiate(desc.clone()) {
        Ok(simulation) => simulation,
        Err(e) => {
            results.push(failed(
                None,
                format!("Failed to instantiate: {}", describe_error(&e)),
            ));
            return (results, timing);
        }
    };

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

        let (produced, render_duration) = match produce_up_to_target_frame(
            runtime,
            &mut simulation,
            &mut blackboard,
            render_size,
            &mut current_frame,
            target_frame,
            config.benchmark,
        ) {
            Ok(out) => out,
            Err(message) => {
                results.push(failed(Some(target_frame), describe(&message)));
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
                *value = DateValue(glam::DVec4::new(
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
            .context("Failed to apply variable overrides")?;
    }

    Ok(blackboard)
}
