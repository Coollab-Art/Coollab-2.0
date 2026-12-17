//! Helper shared by all the kind-specific tests (eg isf_tests) to load their json

use crate::test_definition::{ComparedVariant, NamedVariant, Variant};
use serde::de::DeserializeOwned;
use std::path::Path;
use utils::{Result, is_snake_case};
use utils::{ResultExt, user_error};

/// A compared test's variants. Returns a single default variant when the
/// file doesn't exist.
pub fn load_compared_variants(json_path: &Path) -> Result<Vec<ComparedVariant>> {
    let variants: Vec<ComparedVariant> = read_variants(json_path, None)?;
    for compared in &variants {
        if compared.soak.as_ref().is_some_and(|soak| soak.every == 0) {
            return Err(
                user_error!("a soak in '{}' cycles every 0 frames", json_path.display())
                    .fix("give its `every` a number of frames"),
            );
        }
        if let Some(soak) = &compared.soak
            && soak
                .inputs
                .iter()
                .any(|inputs| inputs.contains_key("render_size"))
        {
            return Err(user_error!(
                "a soak in '{}' gives a render size in its `inputs`",
                json_path.display()
            )
            .fix("cycle the render sizes through its `sizes`"));
        }
        if let Some(frame) = compared
            .counters
            .keys()
            .find(|frame| !compared.frames.contains(frame))
        {
            return Err(user_error!(
                "a variant in '{}' expects counters on frame {frame}, which it doesn't make (its frames: {:?})",
                json_path.display(),
                compared.frames
            )
            .fix("add the frame to its `clock.frames`, or move the expectation to one of them"));
        }
        let last_frame = compared.frames.iter().max().copied().unwrap_or(0);
        if let Some(frame) = (compared.variant.inputs_at.keys()).find(|frame| **frame > last_frame)
        {
            return Err(user_error!(
                "a variant in '{}' sets inputs on frame {frame}, after its last frame, {last_frame}",
                json_path.display()
            )
            .fix("set them on a frame it makes, or add a later frame to its `clock.frames`"));
        }
    }
    Ok(variants)
}

/// A checked test's variants, which give no key only a compared test reads.
/// Returns a single default variant when the file doesn't exist.
pub fn load_checked_variants(json_path: &Path) -> Result<Vec<Variant>> {
    read_variants(
        json_path,
        Some(
            "a checked test's variant gives its `name`, its `inputs`, its `inputs_at` and its `clock`'s `start_time` and `timestep`, nothing else: its check runs the frames it asserts on, and reads what the runtime counted itself (`CheckRun::counted`)",
        ),
    )
}

/// The variants `json_path` holds, the single default one when it holds none
/// or doesn't exist. Errors if a variant name isn't snake_case (it ends up in
/// a reference filename), or if its clock is none; a file that does not
/// parse as `V`s with `parse_fix` as its fix.
fn read_variants<V: NamedVariant + DeserializeOwned + Default>(
    json_path: &Path,
    parse_fix: Option<&str>,
) -> Result<Vec<V>> {
    if !json_path.exists() {
        return Ok(vec![V::default()]);
    }
    let content = std::fs::read_to_string(json_path)
        .with_context(|| format!("Failed to read test config '{}'", json_path.display()))?;
    let parsed: Result<Vec<V>> = json5::from_str(&content)
        .with_context(|| format!("Failed to parse test config '{}'", json_path.display()));
    let variants = match parse_fix {
        Some(fix) => parsed.fix(fix)?,
        None => parsed?,
    };
    if variants.is_empty() {
        return Ok(vec![V::default()]);
    }
    for variant in variants.iter().map(NamedVariant::variant) {
        variant.clock.of_frame(0).with_context(|| {
            format!(
                "reading the clock of a variant in '{}'",
                json_path.display()
            )
        })?;
        // Variant names land in reference image filenames, so hold them to the
        // same snake_case rule as test names (enforced in `discovery`).
        if let Some(name) = &variant.name
            && (name.is_empty() || !is_snake_case(name))
        {
            return Err(user_error!(
                "Variant name '{name}' in '{}' is not snake_case. Use lowercase letters, digits and single underscores (e.g. 'horizontal_fit_x'), just like test names.",
                json_path.display()
            ));
        }
    }
    Ok(variants)
}
