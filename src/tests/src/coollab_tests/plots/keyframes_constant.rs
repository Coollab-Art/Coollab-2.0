//! The Keyframes's keys at 0.2, 0.8 and 0.4, each holding its value up to the next key: a
//! staircase, its two jumps drawn whole and sharp, each one column wide.

use super::{Extrapolation, keyframes};
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    keyframes(
        serde_json::json!([
            {"position": 0, "value": 0.2, "interpolation": "Constant"},
            {"position": 0.4, "value": 0.8, "interpolation": "Constant"},
            {"position": 0.7, "value": 0.4, "interpolation": "Constant"},
        ]),
        Extrapolation::Clamp,
    )
}
