//! A Bezier segment whose position along it is a quadratic of its parameter, not a cubic: its
//! handles' positions 0.1 and 1 - 0.5667 make the cubic term about 0, which its code solves as the
//! quadratic it is - a smooth rise, no hole nor spike where a cubic solver would divide by 0.

use super::{Extrapolation, keyframes};
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    keyframes(
        serde_json::json!([
            {"position": 0, "value": 0, "interpolation": "Bezier", "right_handle": [0.1, 0.8]},
            {"position": 1, "value": 1, "interpolation": "Bezier", "left_handle": [-0.5667, -0.4]},
        ]),
        Extrapolation::Clamp,
    )
}
