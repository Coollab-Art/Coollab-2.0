use serde::{Deserialize, Serialize};
use utils::{Result, nanoseconds_of_seconds, seconds_of_nanoseconds, user_error};

/// A length of time, held in nanoseconds and written in seconds, as its editing spec is.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
#[serde(try_from = "f64", into = "f64")]
pub struct DurationValue(pub i64);

impl TryFrom<f64> for DurationValue {
    type Error = utils::Error;

    fn try_from(seconds: f64) -> Result<Self> {
        Ok(Self(nanoseconds_of_written_seconds(seconds)?))
    }
}

impl From<DurationValue> for f64 {
    fn from(duration: DurationValue) -> Self {
        duration.in_seconds_f64()
    }
}

/// The nanoseconds a time written as `seconds` holds; an error on a `NaN` or an infinity, which
/// a JSON5 file can write. Read back exactly up to about 26 days, a few nanoseconds off past.
pub(crate) fn nanoseconds_of_written_seconds(seconds: f64) -> Result<i64> {
    if !seconds.is_finite() {
        return Err(
            user_error!("a time of {seconds} seconds is not a finite number")
                .fix("write a time in seconds, like 1.5"),
        );
    }
    Ok(nanoseconds_of_seconds(seconds))
}

impl DurationValue {
    pub fn from_seconds_f64(seconds: f64) -> Self {
        Self(nanoseconds_of_seconds(seconds))
    }

    /// Saturating at the longest duration a value holds, past 292 years.
    pub fn from_duration(duration: std::time::Duration) -> Self {
        Self(i64::try_from(duration.as_nanos()).unwrap_or(i64::MAX))
    }

    /// A user error when negative, which no `Duration` holds.
    #[expect(
        clippy::map_err_ignore,
        reason = "a TryFromIntError says only that the number did not fit, which ours says with it"
    )]
    pub fn try_to_duration(&self) -> Result<std::time::Duration> {
        u64::try_from(self.0)
            .map(std::time::Duration::from_nanos)
            .map_err(|_| user_error!("a duration of {} ns is negative", self.0))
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
    fn a_duration_is_written_in_seconds() {
        let read = Value::from_payload(ValueType::Duration, &serde_json::json!(1.5)).unwrap();
        assert_eq!(read, Value::Duration(DurationValue(1_500_000_000)));
        let written = serde_json::to_value(&read).unwrap();
        assert_eq!(written, serde_json::json!({"Duration": 1.5}));
    }

    #[test]
    fn a_saved_duration_reads_back_to_the_nanosecond() {
        for nanoseconds in [0, 1, -7, 123_456_789_012, 2_000_000_000_000_001] {
            let saved = serde_json::to_string(&DurationValue(nanoseconds)).unwrap();
            let read: DurationValue = serde_json::from_str(&saved).unwrap();
            assert_eq!(read, DurationValue(nanoseconds), "{saved}");
        }
    }

    /// An older project's nanoseconds are misread as seconds, but it still opens.
    #[test]
    fn an_older_file_s_nanoseconds_still_open() {
        let read: DurationValue = serde_json::from_str(&i64::MAX.to_string()).unwrap();
        assert_eq!(read, DurationValue(i64::MAX));
    }

    #[test]
    fn a_time_that_is_not_finite_is_refused() {
        assert!(DurationValue::try_from(f64::NAN).is_err());
        assert!(DurationValue::try_from(f64::INFINITY).is_err());
    }
}
