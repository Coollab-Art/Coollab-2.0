use serde::{Deserialize, Serialize};

/// A point in 2D space.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Position2DValue(#[schemars(with = "[f64; 2]")] pub glam::DVec2);
