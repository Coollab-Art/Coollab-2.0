use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FloatValue(pub f32);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FloatMetadata {
    pub default: f32,
    pub identity: Option<f32>,
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub steps: Option<f32>, // E.g. to force to increment 1 by 1 to emulate an int, or force a kernel size to be odd

                            // display_precision: f32 // to allow some vars to have very precise decimals
                            // has_min: bool,
                            // has_max: bool,
                            // is_slider: bool,
                            // is_logarithmic: bool,
}

impl FloatMetadata {
    pub fn default_value(&self) -> FloatValue {
        FloatValue(self.default)
    }

    pub fn min_or_fallback(&self) -> f32 {
        self.min.unwrap_or(0.0)
    }

    pub fn max_or_fallback(&self) -> f32 {
        self.max.unwrap_or(1.0)
    }
}

impl Default for FloatMetadata {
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
