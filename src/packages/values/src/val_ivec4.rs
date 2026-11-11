use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct IVec4Value(#[schemars(with = "[i64; 4]")] pub glam::I64Vec4);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct IVec4Metadata {
    pub default: glam::I64Vec4,
    pub min: Option<glam::I64Vec4>,
    pub max: Option<glam::I64Vec4>,
}

impl IVec4Metadata {
    pub fn default_value(&self) -> IVec4Value {
        IVec4Value(self.default)
    }
}

impl Default for IVec4Metadata {
    fn default() -> Self {
        Self {
            default: glam::I64Vec4::ZERO,
            min: None,
            max: None,
        }
    }
}
