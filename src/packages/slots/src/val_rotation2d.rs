use serde::{Deserialize, Serialize};

/// In radians.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Rotation2DValue(pub f64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Rotation2DMetadata {
    pub default: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl Rotation2DMetadata {
    pub fn default_value(&self) -> Rotation2DValue {
        Rotation2DValue(self.default)
    }
}

impl Default for Rotation2DMetadata {
    fn default() -> Self {
        Self {
            default: 0.0,
            min: None,
            max: None,
        }
    }
}
