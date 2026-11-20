use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct IntVector3Value(#[schemars(with = "[i64; 3]")] pub glam::I64Vec3);
