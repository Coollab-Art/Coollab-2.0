use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct IVec2Value(#[schemars(with = "[i64; 2]")] pub glam::I64Vec2);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct IVec2Metadata {
    pub default: glam::I64Vec2,
    pub min: Option<glam::I64Vec2>,
    pub max: Option<glam::I64Vec2>,
}

impl IVec2Metadata {
    pub fn default_value(&self) -> IVec2Value {
        IVec2Value(self.default)
    }
}

impl Default for IVec2Metadata {
    fn default() -> Self {
        Self {
            default: glam::I64Vec2::ZERO,
            min: None,
            max: None,
        }
    }
}
