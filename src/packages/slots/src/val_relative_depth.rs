use serde::{Deserialize, Serialize};

/// A depth relative to another.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct RelativeDepthValue(pub f64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct RelativeDepthMetadata {
    pub default: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl RelativeDepthMetadata {
    pub fn default_value(&self) -> RelativeDepthValue {
        RelativeDepthValue(self.default)
    }
}

impl Default for RelativeDepthMetadata {
    fn default() -> Self {
        Self {
            default: 0.0,
            min: None,
            max: None,
        }
    }
}
