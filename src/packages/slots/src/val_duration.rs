use serde::{Deserialize, Serialize};

/// A length of time, in nanoseconds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct DurationValue(pub i64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct DurationMetadata {
    pub default: i64,
}

impl DurationMetadata {
    pub fn default_value(&self) -> DurationValue {
        DurationValue(self.default)
    }
}
