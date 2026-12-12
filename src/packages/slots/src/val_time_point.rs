use serde::{Deserialize, Serialize};
use utils::{nanoseconds_of_seconds, seconds_of_nanoseconds};

/// A point on a timeline, in nanoseconds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct TimePointValue(pub i64);

impl TimePointValue {
    pub fn from_seconds_f64(seconds: f64) -> Self {
        Self(nanoseconds_of_seconds(seconds))
    }

    pub fn in_seconds_f64(&self) -> f64 {
        seconds_of_nanoseconds(self.0)
    }
}
