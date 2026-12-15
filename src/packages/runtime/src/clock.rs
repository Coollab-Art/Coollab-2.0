use slots::ClockRole;
use slots::prelude::{
    DurationValue, EventValue, FrequencyValue, IntegerValue, PercentageValue, TimePointValue, Value,
};
use std::time::Duration;

/// What a driver runs a simulation on, and answers the clock roles from
/// (`ClockRole`): its own, outside the simulation, so a recompile keeps it.
/// [`Self::starting_at`] is frame 0, with no delta; [`Self::next`] the frame
/// after. See `250-Clock Roles.md`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clock {
    pub current_time_in_nanoseconds: i64,
    pub frame_delta: Duration,
    pub frame_index: i64,
    /// One more with every frame, a seek's ([`Self::jump_to`]) included: a seek moves the time,
    /// never this back. It counts from 0 again only where its driver starts the clock anew
    /// ([`Self::starting_at`]), as one restarting its simulation ([`crate::Simulation::restart`])
    /// does. A clip's Restart ([`crate::operations::WhileHidden::Restart`]) keeps counting on:
    /// only its time starts over (`ClockRole::StepIndex`).
    pub step_index: i64,
    pub frame_rate_in_hertz: f64,
    /// The frame comes after a seek or a loop ([`Self::jump_to`]).
    pub time_jump: bool,
}

impl Clock {
    /// What a driver gives a scene reading `tick_progress`: a frame of its
    /// clock is no tick of a fixed rate, so it is fully advanced
    /// (`FixedRate`).
    pub const FULLY_ADVANCED_TICK_PROGRESS: PercentageValue = PercentageValue(1.0);

    /// Frame 0, at `current_time_in_nanoseconds`: no time has passed yet.
    pub fn starting_at(current_time_in_nanoseconds: i64, frame_rate_in_hertz: f64) -> Self {
        Self {
            current_time_in_nanoseconds,
            frame_delta: Duration::ZERO,
            frame_index: 0,
            step_index: 0,
            frame_rate_in_hertz,
            time_jump: false,
        }
    }

    /// Frame `frame_index` of a clock moving by `frame_delta` each frame from
    /// `start_in_nanoseconds`: what `next` from `starting_at(start, ..)`
    /// reaches, without stepping there.
    pub fn of_fixed_step(
        start_in_nanoseconds: i64,
        frame_index: u64,
        frame_delta: Duration,
        frame_rate_in_hertz: f64,
    ) -> Self {
        let start = Self::starting_at(start_in_nanoseconds, frame_rate_in_hertz);
        let Some(previous) = frame_index.checked_sub(1) else {
            return start;
        };
        let previous = Self {
            current_time_in_nanoseconds: frame_delta
                .checked_mul(u32::try_from(previous).unwrap_or(u32::MAX))
                .map_or(i64::MAX, |elapsed| {
                    start_in_nanoseconds.saturating_add(DurationValue::from_duration(elapsed).0)
                }),
            frame_index: i64::try_from(previous).unwrap_or(i64::MAX),
            step_index: i64::try_from(previous).unwrap_or(i64::MAX),
            ..start
        };
        previous.next(frame_delta)
    }

    /// The frame after this one, `frame_delta` later, at the same rate.
    pub fn next(&self, frame_delta: Duration) -> Self {
        Self {
            current_time_in_nanoseconds: self
                .current_time_in_nanoseconds
                .saturating_add(DurationValue::from_duration(frame_delta).0),
            frame_delta,
            frame_index: self.frame_index + 1,
            step_index: self.step_index + 1,
            frame_rate_in_hertz: self.frame_rate_in_hertz,
            time_jump: false,
        }
    }

    /// It, its time moved to `current_time_in_nanoseconds` at once: a seek. The frame after this
    /// one, as [`Self::next`] by no delta, its time replaced, and told so (`ClockRole::TimeJump`).
    pub fn jump_to(&self, current_time_in_nanoseconds: i64) -> Self {
        Self {
            current_time_in_nanoseconds,
            time_jump: true,
            ..self.next(Duration::ZERO)
        }
    }

    /// This frame as the renders after its step read it again while its driver holds it: a jump
    /// is told to its step's frame only.
    pub fn held(&self) -> Self {
        Self {
            time_jump: false,
            ..*self
        }
    }

    /// What it gives a scene reading `role`.
    pub fn value_of(&self, role: ClockRole) -> Value {
        match role {
            ClockRole::CurrentTime => {
                Value::TimePoint(TimePointValue(self.current_time_in_nanoseconds))
            }
            ClockRole::FrameDelta => {
                Value::Duration(DurationValue::from_duration(self.frame_delta))
            }
            ClockRole::FrameIndex => Value::Integer(IntegerValue(self.frame_index)),
            ClockRole::StepIndex => Value::Integer(IntegerValue(self.step_index)),
            ClockRole::FrameRate => Value::Frequency(FrequencyValue(self.frame_rate_in_hertz)),
            ClockRole::TimeJump => Value::Event(EventValue::triggered_if(self.time_jump)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::prelude::DataType;
    use slots::SlotType;
    use strum::IntoEnumIterator;

    /// A role parameter is checked against its role's type when asked.
    #[test]
    fn every_clock_role_is_given_a_value_of_its_type() {
        let clock = Clock::starting_at(0, 60.0);
        for role in ClockRole::iter() {
            let expected = DataType::Slot(SlotType::single(role.value_type()));
            assert_eq!(
                DataType::of_value(&clock.value_of(role)),
                expected,
                "{role:?}"
            );
        }
    }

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
        let clock = Clock::starting_at(1_000, 60.0).next(FRAME).next(FRAME);
        assert_eq!(clock.current_time_in_nanoseconds, 1_000 + 2 * 16_666_667);
        assert_eq!(clock.frame_delta, FRAME);
        assert_eq!(clock.frame_index, 2);
        assert_eq!(clock.step_index, 2);
    }

    /// A frame of no delta is still a step: its index moves on, so a seed
    /// drawn from it changes.
    #[test]
    fn every_frame_is_one_more_step() {
        let paused = Clock::starting_at(0, 60.0)
            .next(Duration::ZERO)
            .next(Duration::ZERO);
        assert_eq!(
            paused.value_of(ClockRole::StepIndex),
            Value::Integer(IntegerValue(2))
        );
    }

    #[test]
    fn a_fixed_step_frame_is_where_stepping_reaches() {
        let stepped = (0..3).fold(Clock::starting_at(1_000, 60.0), |clock, _| {
            clock.next(FRAME)
        });
        assert_eq!(Clock::of_fixed_step(1_000, 3, FRAME, 60.0), stepped);
        assert_eq!(
            Clock::of_fixed_step(1_000, 0, FRAME, 60.0),
            Clock::starting_at(1_000, 60.0)
        );
    }

    /// A seek is told to the step it leads to, and only to it.
    #[test]
    fn a_jump_is_told_to_its_frame_only() {
        let jumped = Clock::starting_at(0, 60.0).next(FRAME).jump_to(-5_000);
        assert_eq!(
            jumped.value_of(ClockRole::TimeJump),
            Value::Event(EventValue::triggered_if(true))
        );
        assert_eq!(jumped.current_time_in_nanoseconds, -5_000);
        assert_eq!(jumped.frame_delta, Duration::ZERO);
        assert_eq!((jumped.frame_index, jumped.step_index), (2, 2));
        assert!(!jumped.held().time_jump);
        let after = jumped.next(FRAME);
        assert!(!after.time_jump);
        assert_eq!(after.current_time_in_nanoseconds, -5_000 + 16_666_667);
    }

    /// A paused clock still runs at its rate: the rate is not one over the
    /// delta.
    #[test]
    fn a_frame_of_no_delta_keeps_its_rate() {
        let clock = Clock::starting_at(0, 60.0).next(Duration::ZERO);
        assert_eq!(
            clock.value_of(ClockRole::FrameRate),
            Value::Frequency(FrequencyValue(60.0))
        );
        assert_eq!(clock.frame_index, 1);
    }
}
