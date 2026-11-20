use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Matrix3Value(#[schemars(with = "[f64; 9]")] pub glam::DMat3);
