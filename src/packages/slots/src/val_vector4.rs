use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Vector4Value(#[schemars(with = "[f64; 4]")] pub glam::DVec4);

impl Vector4Value {
    pub const ZERO: Self = Self(glam::DVec4::ZERO);

    pub fn new(x: f64, y: f64, z: f64, w: f64) -> Self {
        Self(glam::DVec4::new(x, y, z, w))
    }
}
