// See `65-Time and FrameIndex Variable Types.md`

use serde::{Deserialize, Serialize};
use std::time::Duration;

const NANOS_PER_SECOND: i64 = 1_000_000_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct TimeValue {
    /// Current time in nanoseconds. i64 gives ~292 years of range with no precision loss.
    time_in_nanoseconds: i64,
    delta_time_in_nanoseconds: i64,
    /// Tracks whether this variable has been updated at least once.
    /// Used to skip the first increment so the first frame sees time=0 (ISF spec).
    /// Also reset to false by Switcher on scene change.
    pub has_been_updated: bool,
}

impl TimeValue {
    pub const ZERO: Self = Self {
        time_in_nanoseconds: 0,
        delta_time_in_nanoseconds: 0,
        has_been_updated: false,
    };

    /// Lossless: precision loss only happens later, when converting to f32 at the GPU boundary.
    pub fn time_in_seconds_f64(&self) -> f64 {
        self.time_in_nanoseconds as f64 / NANOS_PER_SECOND as f64
    }

    /// Lossless: precision loss only happens later, when converting to f32 at the GPU boundary.
    pub fn delta_time_in_seconds_f64(&self) -> f64 {
        self.delta_time_in_nanoseconds as f64 / NANOS_PER_SECOND as f64
    }

    pub fn time_in_nanoseconds_i64(&self) -> i64 {
        self.time_in_nanoseconds
    }

    /// Also recomputes `delta_time` as the difference from the previous value.
    pub fn set_time_in_nanoseconds_i64(&mut self, new_time_in_nanoseconds: i64) {
        self.delta_time_in_nanoseconds = new_time_in_nanoseconds - self.time_in_nanoseconds;
        self.time_in_nanoseconds = new_time_in_nanoseconds;
    }

    pub fn reset(&mut self) {
        self.time_in_nanoseconds = 0;
        self.delta_time_in_nanoseconds = 0;
        self.has_been_updated = false;
    }
}

/// Rounds to the nearest nanosecond, saturating at the ends of `i64`.
pub fn seconds_to_nanoseconds(seconds: f64) -> i64 {
    (seconds * NANOS_PER_SECOND as f64).round() as i64
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum TimestepMode {
    Realtime,
    /// Nanoseconds (not seconds) so accumulation stays precise integer arithmetic.
    Fixed {
        nanoseconds_per_step: i64,
    },
}

impl TimestepMode {
    /// Saturates at `i64::MAX` nanoseconds (~292 years).
    pub fn fixed_from_duration(step: Duration) -> Self {
        Self::Fixed {
            nanoseconds_per_step: i64::try_from(step.as_nanos()).unwrap_or(i64::MAX),
        }
    }
}

#[expect(
    clippy::derivable_impls,
    reason = "an explicit `impl Default` documents that real-time stepping is a design choice"
)]
impl Default for TimestepMode {
    fn default() -> Self {
        Self::Realtime
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TimeMetadata {
    pub is_paused: bool,
    pub speed: f64,
    pub timestep: TimestepMode,
}

impl TimeMetadata {
    pub fn default_value(&self) -> TimeValue {
        TimeValue::ZERO
    }
}

impl Default for TimeMetadata {
    fn default() -> Self {
        Self {
            is_paused: false,
            speed: 1.0,
            timestep: TimestepMode::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `set_time_in_nanoseconds_i64` must subtract BEFORE overwriting
    /// `time_in_nanoseconds`. Swapping the two lines would silently zero out
    /// every delta and break time-derivative nodes.
    #[test]
    fn set_time_computes_delta_against_previous_value() {
        let mut t = TimeValue::ZERO;
        t.set_time_in_nanoseconds_i64(1_000_000_000);
        t.set_time_in_nanoseconds_i64(1_500_000_000);
        assert!((t.delta_time_in_seconds_f64() - 0.5).abs() < 1e-9);
    }

    /// Going through f32 would turn 0.1 s into 100_000_001 ns.
    #[test]
    fn seconds_to_nanoseconds_keeps_decimal_seconds_exact() {
        assert_eq!(seconds_to_nanoseconds(0.1), 100_000_000);
    }

    #[test]
    fn fixed_from_duration_saturates_beyond_i64() {
        assert_eq!(
            TimestepMode::fixed_from_duration(Duration::MAX),
            TimestepMode::Fixed {
                nanoseconds_per_step: i64::MAX
            }
        );
    }
}
