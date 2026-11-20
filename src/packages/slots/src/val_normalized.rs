use serde::{Deserialize, Serialize};

/// In [0, 1].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct NormalizedValue(pub f64);
