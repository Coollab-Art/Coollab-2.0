use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use utils::Result;
use variables::prelude::VariableId;

/// Each ISF file might have an accompanying JSON file containing a list of test cases.
/// Each test case can override resolution, frames, and variable values.
#[derive(Deserialize, Debug)]
pub struct TestCase {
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
            width: default_width(),
            height: default_height(),
            frames: default_frames(),
            variables: HashMap::new(),
        }
    }
}

/// Load test cases from a JSON file.
/// If the file doesn't exist, returns a single default test case.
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
    Ok(cases)
}
