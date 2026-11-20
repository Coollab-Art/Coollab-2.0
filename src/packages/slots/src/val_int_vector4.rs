use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct IntVector4Value(#[schemars(with = "[i64; 4]")] pub glam::I64Vec4);
