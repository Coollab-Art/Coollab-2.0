use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct NumberValue(pub f64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct NumberMetadata {
    pub default: f64,
    pub identity: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub steps: Option<f64>, // E.g. to force to increment 1 by 1 to emulate an int, or force a kernel size to be odd

                            // display_precision: f32 // to allow some vars to have very precise decimals
                            // has_min: bool,
                            // has_max: bool,
                            // is_slider: bool,
                            // is_logarithmic: bool,
}

impl NumberMetadata {
    pub fn default_value(&self) -> NumberValue {
        NumberValue(self.default)
    }

    pub fn min_or_fallback(&self) -> f64 {
        self.min.unwrap_or(0.0)
    }

    pub fn max_or_fallback(&self) -> f64 {
        self.max.unwrap_or(1.0)
    }
}

impl Default for NumberMetadata {
    fn default() -> Self {
        Self {
            default: 0.0,
            identity: None,
            min: None,
            max: None,
            steps: None,
        }
    }
}
