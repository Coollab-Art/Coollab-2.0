use serde::{Deserialize, Serialize};

/// A unit vector in 2D space.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Direction2DValue(#[schemars(with = "[f64; 2]")] pub glam::DVec2);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Direction2DMetadata {
    #[schemars(with = "[f64; 2]")]
    pub default: glam::DVec2,
}

impl Direction2DMetadata {
    pub fn default_value(&self) -> Direction2DValue {
        Direction2DValue(self.default)
    }
}

impl Default for Direction2DMetadata {
    fn default() -> Self {
        Self {
            default: glam::DVec2::ZERO,
        }
    }
}
