use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Matrix4Value(#[schemars(with = "[f64; 16]")] pub glam::DMat4);
