use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Mat4Value(#[schemars(with = "[f64; 16]")] pub glam::DMat4);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Mat4Metadata {
    pub default: glam::DMat4,
}

impl Mat4Metadata {
    pub fn default_value(&self) -> Mat4Value {
        Mat4Value(self.default)
    }
}

impl Default for Mat4Metadata {
    fn default() -> Self {
        Self {
            default: glam::DMat4::IDENTITY,
        }
    }
}
