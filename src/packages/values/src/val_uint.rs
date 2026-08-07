use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UintValue(pub u32);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UintMetadata {
    pub default: u32,
    pub min: Option<u32>,
    pub max: Option<u32>,
}

impl UintMetadata {
    pub fn default_value(&self) -> UintValue {
        UintValue(self.default)
    }

    pub fn min_or_fallback(&self) -> u32 {
        self.min.unwrap_or(0)
    }

    pub fn max_or_fallback(&self) -> u32 {
        self.max.unwrap_or(10)
    }
}

#[allow(clippy::derivable_impls)] // Explicit default makes the intentional choice clear
impl Default for UintMetadata {
    fn default() -> Self {
        Self {
            default: 0,
            min: None,
            max: None,
        }
    }
}
