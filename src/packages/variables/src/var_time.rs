// See `65-Time and FrameIndex Variable Types.md`

use serde::{Deserialize, Serialize};

const NANOS_PER_SECOND: i64 = 1_000_000_000;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TimeData {
    /// Current time in nanoseconds. i64 gives ~292 years of range with no precision loss.
    time_in_nanoseconds: i64,
    /// Delta time in nanoseconds since last update.
    delta_time_in_nanoseconds: i64,
    /// Tracks whether this variable has been updated at least once.
    /// Used to skip the first increment so the first frame sees time=0 (ISF spec).
    /// Also reset to false by Switcher on scene change.
    pub has_been_updated: bool,
}

impl TimeData {
    pub const ZERO: Self = Self {
        time_in_nanoseconds: 0,
        delta_time_in_nanoseconds: 0,
        has_been_updated: false,
    };

    /// Time in seconds. Precision loss only happens when converting to f32 at the GPU boundary.
    pub fn time_in_seconds_f64(&self) -> f64 {
        self.time_in_nanoseconds as f64 / NANOS_PER_SECOND as f64
    }

    /// Delta time in seconds. Precision loss only happens when converting to f32 at the GPU boundary.
    pub fn delta_time_in_seconds_f64(&self) -> f64 {
        self.delta_time_in_nanoseconds as f64 / NANOS_PER_SECOND as f64
    }

    pub fn time_in_nanoseconds_i64(&self) -> i64 {
        self.time_in_nanoseconds
    }

    /// Set the time to a new value in nanoseconds, computing delta_time as the difference.
    pub fn set_time_in_nanoseconds_i64(&mut self, new_time_in_nanoseconds: i64) {
        self.delta_time_in_nanoseconds = new_time_in_nanoseconds - self.time_in_nanoseconds;
        self.time_in_nanoseconds = new_time_in_nanoseconds;
    }

    /// Reset time and delta_time to zero (used by Switcher on scene change).
    pub fn reset(&mut self) {
        self.time_in_nanoseconds = 0;
        self.delta_time_in_nanoseconds = 0;
        self.has_been_updated = false;
    }
}

/// Convert seconds (f32) to nanoseconds (i64).
pub fn seconds_to_nanoseconds(seconds: f32) -> i64 {
    (seconds as f64 * NANOS_PER_SECOND as f64) as i64
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum TimestepMode {
    Realtime,
    /// Fixed timestep stored as nanoseconds for precise integer accumulation.
    /// Use `TimestepMode::fixed_from_seconds()` to create from an f32 seconds value.
    Fixed {
        nanoseconds_per_step: i64,
    },
}

impl TimestepMode {
    pub fn fixed_from_seconds(seconds: f32) -> Self {
        Self::Fixed {
            nanoseconds_per_step: seconds_to_nanoseconds(seconds),
        }
    }
}

#[allow(clippy::derivable_impls)] // Explicit default makes the intentional choice clear
impl Default for TimestepMode {
    fn default() -> Self {
        Self::Realtime
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TimeMetadata {
    pub is_paused: bool,
    pub speed: f32,
    pub timestep: TimestepMode,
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
        let mut t = TimeData::ZERO;
        t.set_time_in_nanoseconds_i64(1_000_000_000);
        t.set_time_in_nanoseconds_i64(1_500_000_000);
        assert!((t.delta_time_in_seconds_f64() - 0.5).abs() < 1e-9);
    }
}
