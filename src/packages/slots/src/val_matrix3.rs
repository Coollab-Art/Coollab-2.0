use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Matrix3Value(#[schemars(with = "[f64; 9]")] pub glam::DMat3);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Matrix3Metadata {
    #[schemars(with = "[f64; 9]")]
    pub default: glam::DMat3,
}

impl Matrix3Metadata {
    pub fn default_value(&self) -> Matrix3Value {
        Matrix3Value(self.default)
    }
}

impl Default for Matrix3Metadata {
    fn default() -> Self {
        Self {
            default: glam::DMat3::IDENTITY,
        }
    }
}
