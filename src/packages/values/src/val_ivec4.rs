use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct IVec4Value(pub glam::IVec4);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct IVec4Metadata {
    pub default: glam::IVec4,
    pub min: Option<glam::IVec4>,
    pub max: Option<glam::IVec4>,
}

impl IVec4Metadata {
    pub fn default_value(&self) -> IVec4Value {
        IVec4Value(self.default)
    }
}

impl Default for IVec4Metadata {
    fn default() -> Self {
        Self {
            default: glam::IVec4::ZERO,
            min: None,
            max: None,
        }
    }
}
