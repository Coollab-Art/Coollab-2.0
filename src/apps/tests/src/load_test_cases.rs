//! Helper shared by all the kind-specific tests (eg isf_tests) to load their json

use crate::test_definition::TestCase;
use std::path::Path;
use utils::{Result, is_snake_case};

/// Returns a single default test case when the file doesn't exist.
/// Errors if a case name isn't snake_case (it ends up in a reference filename).
pub fn load_test_cases(json_path: &Path) -> Result<Vec<TestCase>> {
    if !json_path.exists() {
        return Ok(vec![TestCase::default()]);
    }
    let content = std::fs::read_to_string(json_path)
        .map_err(|e| format!("Failed to read test config '{}': {e}", json_path.display()))?;
    let cases: Vec<TestCase> = json5::from_str(&content)
        .map_err(|e| format!("Failed to parse test config '{}': {e}", json_path.display()))?;
    if cases.is_empty() {
        return Ok(vec![TestCase::default()]);
    }
    // Case names land in reference image filenames, so hold them to the same
    // snake_case rule as test names (enforced in `discovery`).
    for case in &cases {
        if let Some(name) = &case.name
            && (name.is_empty() || !is_snake_case(name))
        {
            return Err(format!(
                "Test case name '{name}' in '{}' is not snake_case. Use lowercase letters, digits and single underscores (e.g. 'horizontal_fit_x'), just like test names.",
                json_path.display()
            )
            .into());
        }
    }
    Ok(cases)
}
