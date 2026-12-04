use serde::{Deserialize, Serialize};

/// A move between two points in 3D space.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Displacement3DValue(#[schemars(with = "[f64; 3]")] pub glam::DVec3);
