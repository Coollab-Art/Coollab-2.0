//! A Bezier segment whose handles cross to the other key (offsets 1 and -1): its position stops
//! at the middle, where the cubic has a double root, then goes on - a curve steep at the middle,
//! drawn whole across it, with no gap.

use super::{Extrapolation, keyframes};
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    keyframes(
        serde_json::json!([
            {"position": 0, "value": 0, "interpolation": "Bezier", "right_handle": [1, 0]},
            {"position": 1, "value": 1, "interpolation": "Bezier", "left_handle": [-1, 0]},
        ]),
        Extrapolation::Clamp,
    )
}
