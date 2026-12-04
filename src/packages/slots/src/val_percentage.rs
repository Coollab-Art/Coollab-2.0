use serde::{Deserialize, Serialize};

/// A percentage of a range, stored as a fraction: 0.9 is 90%. May leave [0, 1].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct PercentageValue(pub f64);
