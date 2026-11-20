use serde::{Deserialize, Serialize};

/// In [0, 1].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct NormalizedValue(pub f64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct NormalizedMetadata {
    pub default: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl NormalizedMetadata {
    pub fn default_value(&self) -> NormalizedValue {
        NormalizedValue(self.default)
    }
}

impl Default for NormalizedMetadata {
    fn default() -> Self {
        Self {
            default: 0.0,
            min: None,
            max: None,
        }
    }
}
