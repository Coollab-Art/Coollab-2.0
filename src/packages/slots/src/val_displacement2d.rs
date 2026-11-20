use serde::{Deserialize, Serialize};

/// A move between two points in 2D space.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Displacement2DValue(#[schemars(with = "[f64; 2]")] pub glam::DVec2);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Displacement2DMetadata {
    #[schemars(with = "[f64; 2]")]
    pub default: glam::DVec2,
}

impl Displacement2DMetadata {
    pub fn default_value(&self) -> Displacement2DValue {
        Displacement2DValue(self.default)
    }
}

impl Default for Displacement2DMetadata {
    fn default() -> Self {
        Self {
            default: glam::DVec2::ZERO,
        }
    }
}
