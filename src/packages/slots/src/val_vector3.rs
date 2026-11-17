use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Vector3Value(#[schemars(with = "[f64; 3]")] pub glam::DVec3);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Vector3Metadata {
    pub default: glam::DVec3,
    pub identity: Option<glam::DVec3>,
    pub min: Option<glam::DVec3>,
    pub max: Option<glam::DVec3>,
}

impl Vector3Metadata {
    pub fn default_value(&self) -> Vector3Value {
        Vector3Value(self.default)
    }
}

impl Default for Vector3Metadata {
    fn default() -> Self {
        Self {
            default: glam::DVec3::ZERO,
            identity: None,
            min: None,
            max: None,
        }
    }
}
