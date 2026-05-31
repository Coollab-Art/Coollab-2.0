use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use utils::{Result, is_snake_case};
use variables::prelude::VariableId;

/// One snapshot test case: resolution, the frames to capture, and any variable
/// overrides applied before rendering. Shared by ISF tests (loaded from a sidecar
/// `.json5`) and graph tests (built in Rust). See `test_runner` for how it's used.
#[derive(Deserialize, Debug, Clone)]
pub struct TestCase {
    /// Optional descriptive name used in the reference image filename
    /// (`{test_name}-{case_name}.png` when present; falls back to
    /// `{test_name}-case{idx}.png` otherwise). Lets a reviewer read what
    /// each case is testing straight off the filename, e.g.
    /// `resize_to_render_size-imghorizontal_fit_x.png` vs the opaque
    /// `-case2.png`.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "default_width")]
    pub width: u32,
    #[serde(default = "default_height")]
    pub height: u32,
    #[serde(default = "default_frames")]
    pub frames: Vec<u32>,
    #[serde(default)]
    pub variables: HashMap<VariableId, serde_json::Value>,
}

fn default_width() -> u32 {
    128
}

fn default_height() -> u32 {
    96
}

fn default_frames() -> Vec<u32> {
    vec![0]
}

impl Default for TestCase {
    fn default() -> Self {
        Self {
            name: None,
            width: default_width(),
            height: default_height(),
            frames: default_frames(),
            variables: HashMap::new(),
        }
    }
}

/// Load test cases from a JSON file.
/// If the file doesn't exist, returns a single default test case.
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
    // snake_case rule as test names (enforced in `test_runner`).
    for case in &cases {
        if let Some(name) = &case.name
            && !is_snake_case(name)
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
