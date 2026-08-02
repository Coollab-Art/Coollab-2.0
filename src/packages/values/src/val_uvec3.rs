use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UVec3Value(pub glam::UVec3);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UVec3Metadata {
    pub default: glam::UVec3,
    pub min: Option<glam::UVec3>,
    pub max: Option<glam::UVec3>,
}

impl UVec3Metadata {
    pub fn default_value(&self) -> UVec3Value {
        UVec3Value(self.default)
    }
}

impl Default for UVec3Metadata {
    fn default() -> Self {
        Self {
            default: glam::UVec3::ZERO,
            min: None,
            max: None,
        }
    }
}
