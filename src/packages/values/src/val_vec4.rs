use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Vec4Value(pub glam::Vec4);

impl Vec4Value {
    pub const ZERO: Self = Self(glam::Vec4::ZERO);

    pub fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self(glam::Vec4::new(x, y, z, w))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Vec4Metadata {
    pub default: glam::Vec4,
    pub identity: Option<glam::Vec4>,
    pub min: Option<glam::Vec4>,
    pub max: Option<glam::Vec4>,
}

impl Vec4Metadata {
    pub fn default_value(&self) -> Vec4Value {
        Vec4Value(self.default)
    }
}

impl Default for Vec4Metadata {
    fn default() -> Self {
        Self {
            default: glam::Vec4::ZERO,
            identity: None,
            min: None,
            max: None,
        }
    }
}
