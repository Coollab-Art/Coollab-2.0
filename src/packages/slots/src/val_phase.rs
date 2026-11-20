use serde::{Deserialize, Serialize};

/// A position in a cycle, in [0, 1).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct PhaseValue(pub f64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct PhaseMetadata {
    pub default: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl PhaseMetadata {
    pub fn default_value(&self) -> PhaseValue {
        PhaseValue(self.default)
    }
}

impl Default for PhaseMetadata {
    fn default() -> Self {
        Self {
            default: 0.0,
            min: None,
            max: None,
        }
    }
}
