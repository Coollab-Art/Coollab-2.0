use serde::{Deserialize, Serialize};

/// A point on a timeline, in nanoseconds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct TimePointValue(pub i64);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default, schemars::JsonSchema)]
pub struct TimePointMetadata {
    pub default: i64,
}

impl TimePointValue {
    pub fn from_seconds_f64(seconds: f64) -> Self {
        Self(nanoseconds_of_seconds(seconds))
    }

    pub fn in_seconds_f64(&self) -> f64 {
        seconds_of_nanoseconds(self.0)
    }
}

impl TimePointMetadata {
    pub fn default_value(&self) -> TimePointValue {
        TimePointValue(self.default)
    }
}

const NANOSECONDS_PER_SECOND: f64 = 1e9;

/// Rounded, so decimal seconds stay exact (0.1 s is 100_000_000 ns).
pub(crate) fn nanoseconds_of_seconds(seconds: f64) -> i64 {
    (seconds * NANOSECONDS_PER_SECOND).round() as i64
}

pub(crate) fn seconds_of_nanoseconds(nanoseconds: i64) -> f64 {
    nanoseconds as f64 / NANOSECONDS_PER_SECOND
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_seconds_stay_exact() {
        assert_eq!(
            TimePointValue::from_seconds_f64(0.1),
            TimePointValue(100_000_000)
        );
    }
}
