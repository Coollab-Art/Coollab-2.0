use serde::{Deserialize, Serialize};

/// A depth relative to another.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct RelativeDepthValue(pub f64);
