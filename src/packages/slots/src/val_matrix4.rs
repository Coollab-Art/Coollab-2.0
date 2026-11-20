use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Matrix4Value(#[schemars(with = "[f64; 16]")] pub glam::DMat4);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Matrix4Metadata {
    #[schemars(with = "[f64; 16]")]
    pub default: glam::DMat4,
}

impl Matrix4Metadata {
    pub fn default_value(&self) -> Matrix4Value {
        Matrix4Value(self.default)
    }
}

impl Default for Matrix4Metadata {
    fn default() -> Self {
        Self {
            default: glam::DMat4::IDENTITY,
        }
    }
}
