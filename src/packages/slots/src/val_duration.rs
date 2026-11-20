use crate::val_time_point::{nanoseconds_of_seconds, seconds_of_nanoseconds};
use serde::{Deserialize, Serialize};

/// A length of time, in nanoseconds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct DurationValue(pub i64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default, schemars::JsonSchema)]
pub struct DurationMetadata {
    pub default: i64,
}

impl DurationValue {
    pub fn from_seconds_f64(seconds: f64) -> Self {
        Self(nanoseconds_of_seconds(seconds))
    }

    /// Saturating at the longest duration a value holds, past 292 years.
    pub fn from_duration(duration: std::time::Duration) -> Self {
        Self(i64::try_from(duration.as_nanos()).unwrap_or(i64::MAX))
    }

    pub fn in_seconds_f64(&self) -> f64 {
        seconds_of_nanoseconds(self.0)
    }
}

impl DurationMetadata {
    pub fn default_value(&self) -> DurationValue {
        DurationValue(self.default)
    }
}
