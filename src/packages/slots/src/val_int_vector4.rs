use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct IntVector4Value(#[schemars(with = "[i64; 4]")] pub glam::I64Vec4);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct IntVector4Metadata {
    #[schemars(with = "[i64; 4]")]
    pub default: glam::I64Vec4,
    #[schemars(with = "Option<[i64; 4]>")]
    pub min: Option<glam::I64Vec4>,
    #[schemars(with = "Option<[i64; 4]>")]
    pub max: Option<glam::I64Vec4>,
}

impl IntVector4Metadata {
    pub fn default_value(&self) -> IntVector4Value {
        IntVector4Value(self.default)
    }
}

impl Default for IntVector4Metadata {
    fn default() -> Self {
        Self {
            default: glam::I64Vec4::ZERO,
            min: None,
            max: None,
        }
    }
}
