use serde::{Deserialize, Serialize};

/// In radians.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct AngleValue(pub f64);
