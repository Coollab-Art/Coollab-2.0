use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Mat4Value(pub glam::Mat4);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Mat4Metadata {
    pub default: glam::Mat4,
}

impl Mat4Metadata {
    pub fn default_value(&self) -> Mat4Value {
        Mat4Value(self.default)
    }
}

impl Default for Mat4Metadata {
    fn default() -> Self {
        Self {
            default: glam::Mat4::IDENTITY,
        }
    }
}
