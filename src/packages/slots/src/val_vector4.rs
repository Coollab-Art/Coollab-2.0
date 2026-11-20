use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Vector4Value(#[schemars(with = "[f64; 4]")] pub glam::DVec4);

impl Vector4Value {
    pub const ZERO: Self = Self(glam::DVec4::ZERO);

    pub fn new(x: f64, y: f64, z: f64, w: f64) -> Self {
        Self(glam::DVec4::new(x, y, z, w))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Vector4Metadata {
    #[schemars(with = "[f64; 4]")]
    pub default: glam::DVec4,
    #[schemars(with = "Option<[f64; 4]>")]
    pub identity: Option<glam::DVec4>,
    #[schemars(with = "Option<[f64; 4]>")]
    pub min: Option<glam::DVec4>,
    #[schemars(with = "Option<[f64; 4]>")]
    pub max: Option<glam::DVec4>,
}

impl Vector4Metadata {
    pub fn default_value(&self) -> Vector4Value {
        Vector4Value(self.default)
    }
}

impl Default for Vector4Metadata {
    fn default() -> Self {
        Self {
            default: glam::DVec4::ZERO,
            identity: None,
            min: None,
            max: None,
        }
    }
}
