use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Mat3Value(pub glam::Mat3);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Mat3Metadata {
    pub default: glam::Mat3,
}

impl Default for Mat3Metadata {
    fn default() -> Self {
        Self {
            default: glam::Mat3::IDENTITY,
        }
    }
}
