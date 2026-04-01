use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct IntData(pub i32);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct IntMetadata {
    pub default: i32,
    pub min: i32,
    pub max: i32,
    pub steps: Option<i32>, // E.g. to force to increment 1 by 1 to emulate an int, or force a kernel size to be odd

                            // has_min: bool,
                            // has_max: bool,
                            // is_slider: bool,
                            // is_logarithmic: bool,
}

impl Default for IntMetadata {
    fn default() -> Self {
        Self {
            default: 0,
            min: 0,
            max: 10,
            steps: None,
        }
    }
}
