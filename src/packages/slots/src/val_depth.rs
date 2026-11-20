use serde::{Deserialize, Serialize};

/// A distance from the viewer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct DepthValue(pub f64);
