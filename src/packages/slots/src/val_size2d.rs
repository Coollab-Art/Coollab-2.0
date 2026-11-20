use serde::{Deserialize, Serialize};

/// A continuous extent, >= 0 on each axis.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Size2DValue(#[schemars(with = "[f64; 2]")] pub glam::DVec2);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Size2DMetadata {
    #[schemars(with = "[f64; 2]")]
    pub default: glam::DVec2,
}

impl Size2DMetadata {
    pub fn default_value(&self) -> Size2DValue {
        Size2DValue(self.default)
    }
}

impl Default for Size2DMetadata {
    fn default() -> Self {
        Self {
            default: glam::DVec2::ZERO,
        }
    }
}
