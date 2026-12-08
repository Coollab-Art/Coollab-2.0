//! The shipped Color Gradient wired into a Color Ramp, nothing wired into its `t`: passed as the
//! function of its `t`, drawn as a ramp - opaque red at the left blending into opaque blue at the
//! middle, held there up to 0.75, then fading out to transparent at the right edge.

use super::shipped_drawn;
use crate::Result;
use crate::coollab_tests::Project;
use coollab_formats::DrawnBy;
use slots::{NamedTable, ValueType};

pub fn test() -> Result<Project> {
    shipped_drawn(
        "Color Gradient",
        DrawnBy::ColorRamp,
        Some((
            NamedTable::KeyframeTable(ValueType::Color),
            serde_json::json!([
                {"position": 0, "value": {"r": 1, "g": 0, "b": 0, "a": 1}, "interpolation": "Linear"},
                {"position": 0.5, "value": {"r": 0, "g": 0.2, "b": 1, "a": 1}, "interpolation": "Constant"},
                {"position": 0.75, "value": {"r": 0, "g": 0.2, "b": 1, "a": 1}, "interpolation": "Linear"},
                {"position": 1, "value": {"r": 0, "g": 0.2, "b": 1, "a": 0}, "interpolation": "Linear"},
            ]),
        )),
        Vec::new(),
    )
}
