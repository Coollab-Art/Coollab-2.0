use serde::{Deserialize, Serialize};

/// In the unit its slot declares.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct LengthValue(pub f64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct LengthMetadata {
    pub default: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl LengthMetadata {
    pub fn default_value(&self) -> LengthValue {
        LengthValue(self.default)
    }
}

impl Default for LengthMetadata {
    fn default() -> Self {
        Self {
            default: 0.0,
            min: None,
            max: None,
        }
    }
}
