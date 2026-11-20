use serde::{Deserialize, Serialize};

/// In [-1, 1].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct SignedNormalizedValue(pub f64);
