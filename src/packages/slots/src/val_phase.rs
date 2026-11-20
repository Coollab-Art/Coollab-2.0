use serde::{Deserialize, Serialize};

/// A position in a cycle, in [0, 1).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct PhaseValue(pub f64);
