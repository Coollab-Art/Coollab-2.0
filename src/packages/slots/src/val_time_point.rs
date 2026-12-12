use crate::val_duration::nanoseconds_of_written_seconds;
use serde::{Deserialize, Serialize};
use utils::{Result, nanoseconds_of_seconds, seconds_of_nanoseconds};

/// A point on a timeline, held in nanoseconds and written in seconds, as its editing spec is.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
#[serde(try_from = "f64", into = "f64")]
pub struct TimePointValue(pub i64);

impl TryFrom<f64> for TimePointValue {
    type Error = utils::Error;

    fn try_from(seconds: f64) -> Result<Self> {
        Ok(Self(nanoseconds_of_written_seconds(seconds)?))
    }
}

impl From<TimePointValue> for f64 {
    fn from(time_point: TimePointValue) -> Self {
        time_point.in_seconds_f64()
    }
}

impl TimePointValue {
    pub fn from_seconds_f64(seconds: f64) -> Self {
        Self(nanoseconds_of_seconds(seconds))
    }

    pub fn in_seconds_f64(&self) -> f64 {
        seconds_of_nanoseconds(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ValueType;
    use crate::prelude::Value;

    #[test]
    fn a_time_point_is_written_in_seconds() {
        let read = Value::from_payload(ValueType::TimePoint, &serde_json::json!(-0.25)).unwrap();
        assert_eq!(read, Value::TimePoint(TimePointValue(-250_000_000)));
        let written = serde_json::to_value(&read).unwrap();
        assert_eq!(written, serde_json::json!({"TimePoint": -0.25}));
    }
}
