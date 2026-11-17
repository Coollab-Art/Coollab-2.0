use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct IntVector2Value(#[schemars(with = "[i64; 2]")] pub glam::I64Vec2);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct IntVector2Metadata {
    pub default: glam::I64Vec2,
    pub min: Option<glam::I64Vec2>,
    pub max: Option<glam::I64Vec2>,
}

impl IntVector2Metadata {
    pub fn default_value(&self) -> IntVector2Value {
        IntVector2Value(self.default)
    }
}

impl Default for IntVector2Metadata {
    fn default() -> Self {
        Self {
            default: glam::I64Vec2::ZERO,
            min: None,
            max: None,
        }
    }
}
