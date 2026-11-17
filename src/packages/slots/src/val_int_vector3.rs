use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct IntVector3Value(#[schemars(with = "[i64; 3]")] pub glam::I64Vec3);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct IntVector3Metadata {
    pub default: glam::I64Vec3,
    pub min: Option<glam::I64Vec3>,
    pub max: Option<glam::I64Vec3>,
}

impl IntVector3Metadata {
    pub fn default_value(&self) -> IntVector3Value {
        IntVector3Value(self.default)
    }
}

impl Default for IntVector3Metadata {
    fn default() -> Self {
        Self {
            default: glam::I64Vec3::ZERO,
            min: None,
            max: None,
        }
    }
}
