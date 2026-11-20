use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct IntVector2Value(#[schemars(with = "[i64; 2]")] pub glam::I64Vec2);
