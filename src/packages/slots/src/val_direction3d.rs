use serde::{Deserialize, Serialize};

/// A unit vector in 3D space.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Direction3DValue(#[schemars(with = "[f64; 3]")] pub glam::DVec3);
