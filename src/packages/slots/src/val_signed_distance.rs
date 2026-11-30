use serde::{Deserialize, Serialize};

/// Negative inside its shape, in the unit of the position it was measured at.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct SignedDistanceValue(pub f64);
