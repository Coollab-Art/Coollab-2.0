use serde::{Deserialize, Serialize};

/// A point in 3D space.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Position3DValue(#[schemars(with = "[f64; 3]")] pub glam::DVec3);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Position3DMetadata {
    #[schemars(with = "[f64; 3]")]
    pub default: glam::DVec3,
}

impl Position3DMetadata {
    pub fn default_value(&self) -> Position3DValue {
        Position3DValue(self.default)
    }
}

impl Default for Position3DMetadata {
    fn default() -> Self {
        Self {
            default: glam::DVec3::ZERO,
        }
    }
}
