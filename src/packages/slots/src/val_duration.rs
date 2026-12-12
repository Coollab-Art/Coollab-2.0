use serde::{Deserialize, Serialize};
use utils::{Result, nanoseconds_of_seconds, seconds_of_nanoseconds, user_error};

/// A length of time, in nanoseconds.
// TODO(Slots) A time slot's editing spec (range, step) is in seconds, but a default written in a
// Brick file deserializes as nanoseconds: an author can get it wrong. Read defaults in seconds,
// still taking the nanoseconds saved files hold.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct DurationValue(pub i64);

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
