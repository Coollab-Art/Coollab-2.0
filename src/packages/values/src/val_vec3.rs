use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Vec3Value(pub glam::Vec3);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Vec3Metadata {
    pub default: glam::Vec3,
    pub identity: Option<glam::Vec3>,
    pub min: Option<glam::Vec3>,
    pub max: Option<glam::Vec3>,
}

impl Vec3Metadata {
    pub fn default_value(&self) -> Vec3Value {
        Vec3Value(self.default)
    }
}

impl Default for Vec3Metadata {
    fn default() -> Self {
        Self {
            default: glam::Vec3::ZERO,
            identity: None,
            min: None,
            max: None,
        }
    }
}
