//! Helper shared by all the kind-specific tests (eg isf_tests) to load their json

use crate::test_definition::Variant;
use std::path::Path;
use utils::{ImageSize, Result, is_snake_case};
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
        if let Some(frame) = variant
            .counters
            .keys()
            .find(|frame| !variant.frames.contains(frame))
        {
            return Err(user_error!(
                "a variant in '{}' expects counters on frame {frame}, which it doesn't make (its frames: {:?})",
                json_path.display(),
                variant.frames
            )
            .fix("add the frame to its `frames`, or move the expectation to one of them"));
        }
        if let Some(soak) = &variant.soak {
            for [width, height] in &soak.sizes {
                ImageSize::new(*width, *height)
                    .with_context(|| format!("a soak's size in '{}'", json_path.display()))?;
            }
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
