use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FloatData(pub f32);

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
