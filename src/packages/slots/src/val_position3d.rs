use serde::{Deserialize, Serialize};

/// A point in 3D space.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Position3DValue(#[schemars(with = "[f64; 3]")] pub glam::DVec3);
