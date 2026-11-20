use serde::{Deserialize, Serialize};

/// In hertz.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct FrequencyValue(pub f64);
