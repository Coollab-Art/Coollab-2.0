use serde::{Deserialize, Serialize};

/// In the unit its slot declares.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct LengthValue(pub f64);
