use serde::{Deserialize, Serialize};

/// A point in 2D space.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Position2DValue(#[schemars(with = "[f64; 2]")] pub glam::DVec2);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Position2DMetadata {
    #[schemars(with = "[f64; 2]")]
    pub default: glam::DVec2,
}

impl Position2DMetadata {
    pub fn default_value(&self) -> Position2DValue {
        Position2DValue(self.default)
    }
}

impl Default for Position2DMetadata {
    fn default() -> Self {
        Self {
            default: glam::DVec2::ZERO,
        }
    }
}
