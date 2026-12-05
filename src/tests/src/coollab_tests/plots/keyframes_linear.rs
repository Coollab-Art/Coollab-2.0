//! The Keyframes's keys at 0, 1 and 0.3, mixed linearly: straight segments up then down, held at
//! the last key's value after it.

use super::{Extrapolation, keyframes};
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    keyframes(
        serde_json::json!([
            {"position": 0, "value": 0, "interpolation": "Linear"},
            {"position": 0.5, "value": 1, "interpolation": "Linear"},
            {"position": 0.8, "value": 0.3, "interpolation": "Linear"},
        ]),
        Extrapolation::Clamp,
    )
}
