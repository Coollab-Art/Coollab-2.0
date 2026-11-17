use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Mat3Value(#[schemars(with = "[f64; 9]")] pub glam::DMat3);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Mat3Metadata {
    pub default: glam::DMat3,
}

impl Mat3Metadata {
    pub fn default_value(&self) -> Mat3Value {
        Mat3Value(self.default)
    }
}

impl Default for Mat3Metadata {
    fn default() -> Self {
        Self {
            default: glam::DMat3::IDENTITY,
        }
    }
}
