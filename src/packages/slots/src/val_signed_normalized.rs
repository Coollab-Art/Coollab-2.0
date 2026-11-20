use serde::{Deserialize, Serialize};

/// In [-1, 1].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct SignedNormalizedValue(pub f64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct SignedNormalizedMetadata {
    pub default: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl SignedNormalizedMetadata {
    pub fn default_value(&self) -> SignedNormalizedValue {
        SignedNormalizedValue(self.default)
    }
}

impl Default for SignedNormalizedMetadata {
    fn default() -> Self {
        Self {
            default: 0.0,
            min: None,
            max: None,
        }
    }
}
