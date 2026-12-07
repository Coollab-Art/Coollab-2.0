//! Helper shared by all the kind-specific tests (eg isf_tests) to load their json

use crate::test_definition::Variant;
use std::path::Path;
use utils::{Result, is_snake_case};
use utils::{ResultExt, user_error};

/// Returns a single default variant when the file doesn't exist.
/// Errors if a variant name isn't snake_case (it ends up in a reference filename).
pub fn load_variants(json_path: &Path) -> Result<Vec<Variant>> {
    if !json_path.exists() {
        return Ok(vec![Variant::default()]);
    }
    let content = std::fs::read_to_string(json_path)
        .with_context(|| format!("Failed to read test config '{}'", json_path.display()))?;
    let variants: Vec<Variant> = json5::from_str(&content)
        .with_context(|| format!("Failed to parse test config '{}'", json_path.display()))?;
    if variants.is_empty() {
        return Ok(vec![Variant::default()]);
    }
    for variant in &variants {
        if variant.soak.as_ref().is_some_and(|soak| soak.every == 0) {
            return Err(
                user_error!("a soak in '{}' cycles every 0 frames", json_path.display())
                    .fix("give its `every` a number of frames"),
            );
        }
        if let Some(soak) = &variant.soak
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
        variant.clock.of_frame(0).with_context(|| {
            format!(
                "reading the clock of a variant in '{}'",
                json_path.display()
            )
        })?;
        if let Some(frame) = variant
            .counters
            .keys()
            .find(|frame| !variant.clock.frames().contains(frame))
        {
            return Err(user_error!(
                "a variant in '{}' expects counters on frame {frame}, which it doesn't make (its frames: {:?})",
                json_path.display(),
                variant.clock.frames()
            )
            .fix("add the frame to its `clock.frames`, or move the expectation to one of them"));
        }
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
