use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Vector3Value(#[schemars(with = "[f64; 3]")] pub glam::DVec3);
