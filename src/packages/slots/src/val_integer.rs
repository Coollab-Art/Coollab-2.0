use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct IntegerValue(pub i64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct IntegerMetadata {
    pub default: i64,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub steps: Option<i64>, // E.g. to force to increment 1 by 1 to emulate an int, or force a kernel size to be odd

                            // has_min: bool,
                            // has_max: bool,
                            // is_slider: bool,
                            // is_logarithmic: bool,
}

impl IntegerMetadata {
    pub fn default_value(&self) -> IntegerValue {
        IntegerValue(self.default)
    }

    pub fn min_or_fallback(&self) -> i64 {
        self.min.unwrap_or(0)
    }

    pub fn max_or_fallback(&self) -> i64 {
        self.max.unwrap_or(10)
    }
}

#[expect(
    clippy::derivable_impls,
    reason = "an explicit `impl Default` documents each default as a design choice"
)]
impl Default for IntegerMetadata {
    fn default() -> Self {
        Self {
            default: 0,
            min: None,
            max: None,
            steps: None,
        }
    }
}
