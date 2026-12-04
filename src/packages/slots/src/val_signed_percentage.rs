use serde::{Deserialize, Serialize};

/// A signed percentage of a range, stored as a fraction: -0.5 is -50%. May leave [-1, 1].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct SignedPercentageValue(pub f64);
