use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Vec3Value(#[schemars(with = "[f64; 3]")] pub glam::DVec3);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Vec3Metadata {
    pub default: glam::DVec3,
    pub identity: Option<glam::DVec3>,
    pub min: Option<glam::DVec3>,
    pub max: Option<glam::DVec3>,
}

impl Vec3Metadata {
    pub fn default_value(&self) -> Vec3Value {
        Vec3Value(self.default)
    }
}

impl Default for Vec3Metadata {
    fn default() -> Self {
        Self {
            default: glam::DVec3::ZERO,
            identity: None,
            min: None,
            max: None,
        }
    }
}
