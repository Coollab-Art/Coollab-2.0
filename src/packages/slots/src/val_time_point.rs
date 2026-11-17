use serde::{Deserialize, Serialize};

/// A point on a timeline, in nanoseconds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct TimePointValue(pub i64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct TimePointMetadata {
    pub default: i64,
}

impl TimePointMetadata {
    pub fn default_value(&self) -> TimePointValue {
        TimePointValue(self.default)
    }
}
