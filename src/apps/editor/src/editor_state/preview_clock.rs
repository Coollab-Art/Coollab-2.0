//! The clock the preview plays on: playing or paused, its speed, a drag or a jump of its time.

use super::driven_simulation::Advance;
use runtime::Clock;
use serde::{Deserialize, Serialize};
use slots::prelude::DurationValue;
use std::time::Duration;
use web_time::Instant;

/// The clock the preview runs on, and how it plays: every simulation it drives - the preview's,
/// the widget renders' - steps on it, and none while it is paused (`354-Preview Playback.md`).
#[derive(Debug)]
pub struct PreviewClock {
    /// The last frame's: frame 0 before the first.
    pub last: Clock,
    pub playback: Playback,
    /// Whether a step ran on `last`: not at frame 0, nor after a jump, whose step is `last`
    /// itself.
    last_stepped: bool,
    /// When the last frame played: `None` before the first, and while paused, so resuming
    /// doesn't count the pause.
    played_at: Option<Instant>,
    /// How far a drag moved the time forward since the last frame: the next one steps by it.
    dragged: Duration,
    /// What the last frame did, which the widget renders follow.
    last_advance: Advance,
}

impl Default for PreviewClock {
    fn default() -> Self {
        Self::starting_at(0, Playback::default())
    }
}

impl PreviewClock {
    /// Frame 0 at `time_in_nanoseconds`: where a project reopens.
    pub fn starting_at(time_in_nanoseconds: i64, playback: Playback) -> Self {
        Self {
            last: Clock::starting_at(time_in_nanoseconds, PREVIEW_FRAME_RATE_IN_HERTZ),
            playback,
            last_stepped: false,
            played_at: None,
            dragged: Duration::ZERO,
            last_advance: Advance::Hold,
        }
    }

    /// The clock of the next frame, and whether the simulations step on it. Playing, the last
    /// one's moved by the real time elapsed since - capped at `Clock::MAX_LIVE_FRAME_DELTA`
    /// before the speed scales it - and by a drag; paused, only by a drag. Frame 0 and the frame
    /// a jump leads to are stepped on as they are.
    pub(super) fn next(&mut self, now: Instant) -> (Clock, Advance) {
        let mut delta = std::mem::take(&mut self.dragged);
        let played_at = if self.playback.playing {
            self.played_at.replace(now)
        } else {
            self.played_at.take();
            None
        };
        if let Some(played_at) = played_at {
            let real = (now - played_at).min(Clock::MAX_LIVE_FRAME_DELTA);
            // No upper bound on the speed: a delta past what a `Duration` holds saturates.
            let scaled = Duration::try_from_secs_f64(real.as_secs_f64() * self.playback.speed)
                .unwrap_or(Duration::MAX);
            delta = delta.saturating_add(scaled);
        }
        let moves = self.playback.playing || !delta.is_zero();
        let advance = match (moves, self.last_stepped) {
            (false, _) => Advance::Hold,
            (true, false) => {
                self.last_stepped = true;
                // The frame after steps by what this one could not.
                self.dragged = delta;
                Advance::Step
            }
            (true, true) => {
                self.last = self.last.next(delta);
                Advance::Step
            }
        };
        self.last_advance = advance;
        (self.last, advance)
    }

    /// What the last frame did.
    pub(super) fn last_advance(&self) -> Advance {
        self.last_advance
    }

    /// The time shown: the last frame's, and a drag not stepped yet.
    pub fn time_in_nanoseconds(&self) -> i64 {
        (self.last.current_time_in_nanoseconds)
            .saturating_add(DurationValue::from_duration(self.dragged).0)
    }

    /// The time dragged to `time_in_nanoseconds`: forward, the simulations step by the change, as
    /// if time flew, whether playing or paused; backward, a jump.
    // TODO(Time) a backward drag replaying the simulation from 0 to the time, as an export would
    // (`Timeline.md`), rather than a jump keeping the state.
    pub fn drag_to(&mut self, time_in_nanoseconds: i64) {
        let shown = self.time_in_nanoseconds();
        if time_in_nanoseconds < shown {
            self.jump_to(time_in_nanoseconds);
        } else {
            let forward = time_in_nanoseconds.saturating_sub(shown);
            let forward = Duration::from_nanos(u64::try_from(forward).unwrap_or(0));
            self.dragged = self.dragged.saturating_add(forward);
        }
    }

    /// The time moved to `time_in_nanoseconds` at once, the state kept: told to the next step
    /// (`Clock::jump_to`). Paused, the preview shows the new time without stepping.
    pub fn jump_to(&mut self, time_in_nanoseconds: i64) {
        self.last = self.last.jump_to(time_in_nanoseconds);
        self.last_stepped = false;
        self.dragged = Duration::ZERO;
    }

    /// Back to frame 0 at time 0, playing as it was.
    pub fn restart(&mut self) {
        *self = Self::starting_at(0, self.playback);
    }
}

/// Whether the preview plays, and how fast.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Playback {
    pub playing: bool,
    /// How many seconds of the scene's time a second of real time is: strictly positive, pausing
    /// is how time stops.
    pub speed: f64,
}

/// A project never opened on this machine plays, at the real speed.
impl Default for Playback {
    fn default() -> Self {
        Self {
            playing: true,
            speed: 1.0,
        }
    }
}

/// The rate the preview gives its clock: a nominal one, since one over each
/// frame's real delta would re-key every scene reading it with each jitter.
// TODO(Time) the display's refresh rate, or the root clock's setting.
const PREVIEW_FRAME_RATE_IN_HERTZ: f64 = 60.0;

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);
    const FRAME: Duration = Duration::from_millis(10);

    /// A clock past its frame 0, playing at `speed`, last played at `start`.
    fn playing(speed: f64, start: Instant) -> PreviewClock {
        let mut clock = PreviewClock::starting_at(
            0,
            Playback {
                playing: true,
                speed,
            },
        );
        clock.next(start);
        clock.next(start);
        clock
    }

    fn time_of(clock: &PreviewClock) -> i64 {
        clock.last.current_time_in_nanoseconds
    }

    /// The real time is capped before the speed scales it: at x4, a frame moves 4 times its real
    /// time, and a hitch 4 times the cap.
    #[test]
    fn the_speed_scales_the_capped_real_time() {
        let start = Instant::now();
        let mut clock = playing(4.0, start);
        let (_, advance) = clock.next(start + FRAME);
        assert_eq!(advance, Advance::Step);
        assert_eq!(clock.last.frame_delta, 4 * FRAME);
        clock.next(start + FRAME + 2 * SECOND);
        assert_eq!(clock.last.frame_delta, 4 * Clock::MAX_LIVE_FRAME_DELTA);
    }

    /// Paused, frames hold; resuming does not count the pause.
    #[test]
    fn a_pause_holds_and_resumes_where_it_was() {
        let start = Instant::now();
        let mut clock = playing(1.0, start);
        clock.playback.playing = false;
        let (_, advance) = clock.next(start + SECOND);
        assert_eq!(advance, Advance::Hold);
        let paused_at = time_of(&clock);
        clock.playback.playing = true;
        clock.next(start + 10 * SECOND);
        clock.next(start + 10 * SECOND + FRAME);
        assert_eq!(
            time_of(&clock),
            paused_at + DurationValue::from_duration(FRAME).0
        );
    }

    /// Paused, a forward drag steps by the change, uncapped; a backward one jumps, held.
    #[test]
    fn a_forward_drag_steps_and_a_backward_one_jumps() {
        let start = Instant::now();
        let mut clock = playing(1.0, start);
        clock.playback.playing = false;
        let before = time_of(&clock);
        clock.drag_to(before + 3_000_000_000);
        let (stepped, advance) = clock.next(start + FRAME);
        assert_eq!(advance, Advance::Step);
        assert_eq!(stepped.frame_delta, 3 * SECOND);
        assert!(!stepped.time_jump);

        clock.drag_to(before);
        let (held, advance) = clock.next(start + 2 * FRAME);
        assert_eq!(advance, Advance::Hold);
        assert_eq!(held.current_time_in_nanoseconds, before);
        assert!(held.time_jump);
    }

    /// Playing, the frame a jump leads to is stepped on as it is, telling the jump; the frame
    /// after moves on from it.
    #[test]
    fn a_jump_is_stepped_on_then_moved_on_from() {
        let start = Instant::now();
        let mut clock = playing(1.0, start);
        clock.jump_to(-1_000_000_000);
        let (jumped, advance) = clock.next(start + FRAME);
        assert_eq!(advance, Advance::Step);
        assert!(jumped.time_jump);
        assert_eq!(jumped.current_time_in_nanoseconds, -1_000_000_000);
        let (after, _) = clock.next(start + 2 * FRAME);
        assert!(!after.time_jump);
        assert!(after.current_time_in_nanoseconds > -1_000_000_000);
    }
}
