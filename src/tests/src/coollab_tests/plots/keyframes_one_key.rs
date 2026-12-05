//! The Keyframes of a single key, at 0.3 holding 0.6: its value everywhere, a flat line.

use super::{Extrapolation, keyframes};
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    keyframes(
        serde_json::json!([{"position": 0.3, "value": 0.6, "interpolation": "Linear"}]),
        Extrapolation::Repeat,
    )
}
