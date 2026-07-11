use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Mat4Value(pub glam::Mat4);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Mat4Metadata {
    pub default: glam::Mat4,
}

impl Default for Mat4Metadata {
    fn default() -> Self {
        Self {
            default: glam::Mat4::IDENTITY,
        }
    }
}
