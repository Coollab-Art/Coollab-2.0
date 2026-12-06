use serde::{Deserialize, Serialize};

/// How present something is, stored as a fraction: 0.9 is 90%. May leave [0, 1].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct OpacityValue(pub f64);
