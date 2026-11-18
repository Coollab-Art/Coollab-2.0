use slots::ClockRole;
use slots::prelude::{DurationValue, EventValue, FrequencyValue, IntegerValue, TimePointValue, Value};
use std::time::Duration;

/// What a driver runs a simulation on, and answers the clock roles from
/// (`ClockRole`): its own, outside the simulation, so a recompile keeps it.
/// Frame 0 shows time 0 by what a clock is: [`Self::starting_at`] is frame 0,
/// [`Self::next`] the frame after.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clock {
    pub current_time_in_nanoseconds: i64,
    pub frame_delta: Duration,
    pub frame_index: i64,
    pub frame_rate_in_hertz: f64,
    /// The frame comes after a seek or a loop.
    pub time_jump: bool,
}

impl Clock {
    /// Frame 0, at `current_time_in_nanoseconds`: no time has passed yet.
    pub fn starting_at(current_time_in_nanoseconds: i64, frame_rate_in_hertz: f64) -> Self {
        Self {
            current_time_in_nanoseconds,
            frame_delta: Duration::ZERO,
            frame_index: 0,
            frame_rate_in_hertz,
            time_jump: false,
        }
    }

    /// The frame after this one, `frame_delta` later.
    pub fn next(&self, frame_delta: Duration, frame_rate_in_hertz: f64) -> Self {
        let delta_in_nanoseconds = i64::try_from(frame_delta.as_nanos()).unwrap_or(i64::MAX);
        Self {
            current_time_in_nanoseconds: self
                .current_time_in_nanoseconds
                .saturating_add(delta_in_nanoseconds),
            frame_delta,
            frame_index: self.frame_index + 1,
            frame_rate_in_hertz,
            time_jump: false,
        }
    }

    /// What it gives a scene reading `role`.
    pub fn value_of(&self, role: ClockRole) -> Value {
        match role {
            ClockRole::CurrentTime => {
                Value::TimePoint(TimePointValue(self.current_time_in_nanoseconds))
            }
            ClockRole::FrameDelta => Value::Duration(DurationValue(
                i64::try_from(self.frame_delta.as_nanos()).unwrap_or(i64::MAX),
            )),
            ClockRole::FrameIndex => Value::Integer(IntegerValue(self.frame_index)),
            ClockRole::FrameRate => Value::Frequency(FrequencyValue(self.frame_rate_in_hertz)),
            ClockRole::TimeJump => Value::Event(EventValue::new(self.time_jump)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_nanos(16_666_667);

    /// ISF's first frame: TIME, TIMEDELTA and FRAMEINDEX all 0.
    #[test]
    fn frame_0_is_at_its_start_with_no_delta() {
        let clock = Clock::starting_at(0, 60.0);
        assert_eq!(
            clock.value_of(ClockRole::CurrentTime),
            Value::TimePoint(TimePointValue(0))
        );
        assert_eq!(
            clock.value_of(ClockRole::FrameDelta),
            Value::Duration(DurationValue(0))
        );
        assert_eq!(
            clock.value_of(ClockRole::FrameIndex),
            Value::Integer(IntegerValue(0))
        );
    }

    #[test]
    fn the_next_frame_moves_by_its_delta() {
        let clock = Clock::starting_at(1_000, 60.0).next(FRAME, 60.0).next(FRAME, 60.0);
        assert_eq!(clock.current_time_in_nanoseconds, 1_000 + 2 * 16_666_667);
        assert_eq!(clock.frame_delta, FRAME);
        assert_eq!(clock.frame_index, 2);
    }

    /// A paused clock still runs at its rate: the rate is not one over the
    /// delta.
    #[test]
    fn a_frame_of_no_delta_keeps_its_rate() {
        let clock = Clock::starting_at(0, 60.0).next(Duration::ZERO, 60.0);
        assert_eq!(
            clock.value_of(ClockRole::FrameRate),
            Value::Frequency(FrequencyValue(60.0))
        );
        assert_eq!(clock.frame_index, 1);
    }
}
