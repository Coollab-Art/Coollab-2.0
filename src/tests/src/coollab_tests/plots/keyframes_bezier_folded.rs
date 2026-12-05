//! A Bezier segment whose handles reach past the other key (offsets 1.5 and -1.5): its curve folds
//! back on itself, several values at one position. The function takes the first along the curve,
//! so the plot jumps where that one ends, the jump drawn whole.

use super::{Extrapolation, keyframes};
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    keyframes(
        serde_json::json!([
            {"position": 0, "value": 0, "interpolation": "Bezier", "right_handle": [1.5, 0]},
            {"position": 1, "value": 1, "interpolation": "Bezier", "left_handle": [-1.5, 0]},
        ]),
        Extrapolation::Clamp,
    )
}
