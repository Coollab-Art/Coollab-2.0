//! The Keyframes's keys at 0 and 1, the segment between them a Bezier curve its flat handles shape
//! as an ease in-out: an S, leaving the first key and reaching the second flat.

use super::{Extrapolation, keyframes};
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    keyframes(
        serde_json::json!([
            {"position": 0, "value": 0, "interpolation": "Bezier", "right_handle": [0.4, 0]},
            {"position": 1, "value": 1, "interpolation": "Bezier", "left_handle": [-0.4, 0]},
        ]),
        Extrapolation::Clamp,
    )
}
