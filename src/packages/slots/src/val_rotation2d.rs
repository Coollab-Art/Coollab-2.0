use serde::{Deserialize, Serialize};

/// In radians.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct Rotation2DValue(pub f64);
