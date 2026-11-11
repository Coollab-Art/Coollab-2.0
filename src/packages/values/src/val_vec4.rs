use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Vec4Value(#[schemars(with = "[f64; 4]")] pub glam::DVec4);

impl Vec4Value {
    pub const ZERO: Self = Self(glam::DVec4::ZERO);

    pub fn new(x: f64, y: f64, z: f64, w: f64) -> Self {
        Self(glam::DVec4::new(x, y, z, w))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Vec4Metadata {
    pub default: glam::DVec4,
    pub identity: Option<glam::DVec4>,
    pub min: Option<glam::DVec4>,
    pub max: Option<glam::DVec4>,
}

impl Vec4Metadata {
    pub fn default_value(&self) -> Vec4Value {
        Vec4Value(self.default)
    }
}

impl Default for Vec4Metadata {
    fn default() -> Self {
        Self {
            default: glam::DVec4::ZERO,
            identity: None,
            min: None,
            max: None,
        }
    }
}
