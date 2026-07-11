use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UVec4Value(pub glam::UVec4);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UVec4Metadata {
    pub default: glam::UVec4,
    pub min: Option<glam::UVec4>,
    pub max: Option<glam::UVec4>,
}

impl Default for UVec4Metadata {
    fn default() -> Self {
        Self {
            default: glam::UVec4::ZERO,
            min: None,
            max: None,
        }
    }
}
