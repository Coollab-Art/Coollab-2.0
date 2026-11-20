use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Vector2Value(#[schemars(with = "[f64; 2]")] pub glam::DVec2);
