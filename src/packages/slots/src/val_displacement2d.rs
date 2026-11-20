use serde::{Deserialize, Serialize};

/// A move between two points in 2D space.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Displacement2DValue(#[schemars(with = "[f64; 2]")] pub glam::DVec2);
