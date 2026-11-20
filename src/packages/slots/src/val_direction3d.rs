use serde::{Deserialize, Serialize};

/// A unit vector in 3D space.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Direction3DValue(#[schemars(with = "[f64; 3]")] pub glam::DVec3);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Direction3DMetadata {
    #[schemars(with = "[f64; 3]")]
    pub default: glam::DVec3,
}

impl Direction3DMetadata {
    pub fn default_value(&self) -> Direction3DValue {
        Direction3DValue(self.default)
    }
}

impl Default for Direction3DMetadata {
    fn default() -> Self {
        Self {
            default: glam::DVec3::ZERO,
        }
    }
}
