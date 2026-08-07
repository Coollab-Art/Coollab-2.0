use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UVec2Value(pub glam::UVec2);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UVec2Metadata {
    pub default: glam::UVec2,
    pub min: Option<glam::UVec2>,
    pub max: Option<glam::UVec2>,
}

impl UVec2Metadata {
    pub fn default_value(&self) -> UVec2Value {
        UVec2Value(self.default)
    }
}

impl Default for UVec2Metadata {
    fn default() -> Self {
        Self {
            default: glam::UVec2::ZERO,
            min: None,
            max: None,
        }
    }
}
