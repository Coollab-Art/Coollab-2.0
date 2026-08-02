use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct IVec3Value(pub glam::IVec3);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct IVec3Metadata {
    pub default: glam::IVec3,
    pub min: Option<glam::IVec3>,
    pub max: Option<glam::IVec3>,
}

impl IVec3Metadata {
    pub fn default_value(&self) -> IVec3Value {
        IVec3Value(self.default)
    }
}

impl Default for IVec3Metadata {
    fn default() -> Self {
        Self {
            default: glam::IVec3::ZERO,
            min: None,
            max: None,
        }
    }
}
