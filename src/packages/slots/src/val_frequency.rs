use serde::{Deserialize, Serialize};

/// In hertz.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct FrequencyValue(pub f64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct FrequencyMetadata {
    pub default: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl FrequencyMetadata {
    pub fn default_value(&self) -> FrequencyValue {
        FrequencyValue(self.default)
    }
}

impl Default for FrequencyMetadata {
    fn default() -> Self {
        Self {
            default: 0.0,
            min: None,
            max: None,
        }
    }
}
