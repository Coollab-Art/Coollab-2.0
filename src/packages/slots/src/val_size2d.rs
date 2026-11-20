use serde::{Deserialize, Serialize};

/// A continuous extent, >= 0 on each axis.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Size2DValue(#[schemars(with = "[f64; 2]")] pub glam::DVec2);
