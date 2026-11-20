use serde::{Deserialize, Serialize};

/// A unit vector in 2D space.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Direction2DValue(#[schemars(with = "[f64; 2]")] pub glam::DVec2);
