//! The clock a live driver plays a simulation on - the editor's preview, the Player: playing or
//! paused, at the speed each frame gives, its time stepped or jumped to, moved on by real time or
//! following a played position - the audio heard, while a file plays (`354-Preview Playback.md`,
//! `366-Audio File Playback.md`).

use crate::Clock;
use slots::prelude::DurationValue;
use std::time::Duration;
use utils::{Error, Result, user_error};
use web_time::Instant;

/// A [`Clock`] moved on each frame, playing or stepped to: by real time ([`Self::next`], at the
/// speed the caller gives each frame - the editor reads it from its document), or by a played
/// position it follows ([`Self::next_following`]). Each gives the clock its simulations step on.
#[derive(Debug, Clone)]
pub struct LiveClock {
    /// The last frame's, or frame 0 before the first.
    current: Clock,
    /// Whether a [`Self::next`] gave `current` yet: not frame 0, nor the frame a jump lands on,
    /// which the next frame is.
    current_given: bool,
    playing: bool,
    /// When the last frame played: `None` before the first, and while paused, so resuming
    /// doesn't count the pause.
    played_at: Option<Instant>,
    /// The time moved since `current` that no frame moved by yet: a step forward, or what the
    /// frame giving frame 0 or a jump could not move by.
    unstepped: Duration,
    /// Whether the time was moved - stepped, jumped, restarted - since [`Self::take_moved_to`] last
    /// said: what a playback the clock follows is moved to.
    moved: bool,
}

impl LiveClock {
    /// The most a frame moves by of real time: past it - a hitch, a breakpoint - the whole
    /// simulation's time slows together, and no call substeps or ticks to catch up. Capped before
    /// the speed scales it (`272-Substepped Calls.md`).
    pub const MAX_REAL_FRAME_DELTA: Duration = Duration::from_millis(50);

    /// Frame 0 at `time_in_nanoseconds`.
    pub fn starting_at(time_in_nanoseconds: i64, playing: bool, frame_rate_in_hertz: f64) -> Self {
        Self {
            current: Clock::starting_at(time_in_nanoseconds, frame_rate_in_hertz),
            current_given: false,
            playing,
            played_at: None,
            unstepped: Duration::ZERO,
            moved: true,
        }
    }

    /// The clock of the frame starting at `now`, once per frame. Playing, the last one's moved by
    /// the real time elapsed since - capped at [`Self::MAX_REAL_FRAME_DELTA`] before `speed`
    /// scales it - and by a step forward; paused, only by a step. Frame 0 and the frame a jump
    /// lands on are given as they are, before moving on.
    pub fn next(&mut self, now: Instant, speed: PlaybackSpeed) -> Clock {
        let delta = std::mem::take(&mut self.unstepped).saturating_add(self.played(now, speed));
        self.advance_by((self.playing || !delta.is_zero()).then_some(delta))
    }

    /// The clock of the frame starting at `now` while it follows a played position, the time
    /// heard: [`Self::next`], but moved by how far the time heard got past the last frame's
    /// rather than by real time - uncapped, so a hitch makes the picture jump ahead instead of
    /// slowing it -, and never back, a time heard behind holding it, as a paused playback does.
    /// A step forward moved the playback ([`Self::take_moved_to`]), so the time heard brings it.
    pub fn next_following(&mut self, now: Instant, heard_in_nanoseconds: i64) -> Clock {
        self.played_at = self.playing.then_some(now);
        self.unstepped = Duration::ZERO;
        let ahead = heard_in_nanoseconds.saturating_sub(self.current.current_time_in_nanoseconds);
        self.advance_by(
            (DurationValue(ahead).try_to_duration().ok()).filter(|ahead| !ahead.is_zero()),
        )
    }

    /// Where the time was moved - stepped, jumped, restarted - since the last call, if it was:
    /// once each, from frame 0's creation on. What a playback the clock follows seeks to.
    pub fn take_moved_to(&mut self) -> Option<i64> {
        std::mem::take(&mut self.moved).then(|| self.time_in_nanoseconds())
    }

    /// This frame's clock: the last one moved by `delta`, or held at `None`. Frame 0 and the
    /// frame a jump lands on are given as they are, `delta` left for the next frame to move by.
    fn advance_by(&mut self, delta: Option<Duration>) -> Clock {
        if !std::mem::replace(&mut self.current_given, true) {
            self.unstepped = delta.unwrap_or_default();
        } else if let Some(delta) = delta {
            self.current = self.current.next(delta);
        }
        self.current
    }

    /// The real time played since the last frame, scaled by `speed`.
    fn played(&mut self, now: Instant, speed: PlaybackSpeed) -> Duration {
        let played_at = std::mem::replace(&mut self.played_at, self.playing.then_some(now))
            .filter(|_| self.playing);
        let Some(played_at) = played_at else {
            return Duration::ZERO;
        };
        let real = (now - played_at).min(Self::MAX_REAL_FRAME_DELTA);
        // No upper bound on the speed: a delta past what a `Duration` holds saturates.
        Duration::try_from_secs_f64(real.as_secs_f64() * speed.0).unwrap_or(Duration::MAX)
    }

    /// The last frame's clock.
    pub fn current(&self) -> Clock {
        self.current
    }

    /// The time shown: the last frame's, and a step forward not taken yet.
    pub fn time_in_nanoseconds(&self) -> i64 {
        (self.current.current_time_in_nanoseconds)
            .saturating_add(DurationValue::from_duration(self.unstepped).0)
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    /// The time moved to `time_in_nanoseconds` step by step: forward, the next frame moves by the
    /// change, as if time flew, whether playing or paused; backward, a jump.
    // TODO(Time) backward, the simulation replayed from 0 to the time, as an export would
    // (`Timeline.md`), rather than a jump keeping the state.
    pub fn step_to(&mut self, time_in_nanoseconds: i64) {
        let shown = self.time_in_nanoseconds();
        if time_in_nanoseconds < shown {
            self.jump_to(time_in_nanoseconds);
            return;
        }
        self.moved = true;
        if let Ok(forward) =
            DurationValue(time_in_nanoseconds.saturating_sub(shown)).try_to_duration()
        {
            self.unstepped = self.unstepped.saturating_add(forward);
        }
    }

    /// The time moved to `time_in_nanoseconds` at once, the state kept: the next frame is the jump
    /// (`Clock::jump_to`), told to the step it leads to.
    pub fn jump_to(&mut self, time_in_nanoseconds: i64) {
        self.current = self.current.jump_to(time_in_nanoseconds);
        self.current_given = false;
        self.unstepped = Duration::ZERO;
        self.moved = true;
    }

    /// Back to frame 0 at time 0, playing or paused as it was.
    pub fn restart(&mut self) {
        *self = Self::starting_at(0, self.playing, self.current.frame_rate_in_hertz);
    }
}

/// How many seconds of a clock's time a second of real time is: positive and finite, pausing is
/// how time stops. Saved as its number.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct PlaybackSpeed(f64);

impl PlaybackSpeed {
    pub const REAL_TIME: Self = Self(1.0);

    /// A user error when `speed` is not positive and finite.
    pub fn new(speed: f64) -> Result<Self> {
        if speed > 0.0 && speed.is_finite() {
            Ok(Self(speed))
        } else {
            Err(user_error!("a speed of {speed} is not a speed to play at")
                .fix("give a positive speed, or pause to stop time"))
        }
    }

    pub fn get(self) -> f64 {
        self.0
    }
}

impl Default for PlaybackSpeed {
    fn default() -> Self {
        Self::REAL_TIME
    }
}

impl TryFrom<f64> for PlaybackSpeed {
    type Error = Error;

    fn try_from(speed: f64) -> Result<Self> {
        Self::new(speed)
    }
}

impl From<PlaybackSpeed> for f64 {
    fn from(speed: PlaybackSpeed) -> Self {
        speed.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);
    const FRAME: Duration = Duration::from_millis(10);

    const REAL_TIME: PlaybackSpeed = PlaybackSpeed::REAL_TIME;

    /// A clock past its frame 0, playing, last played at `start`.
    fn playing(start: Instant) -> LiveClock {
        let mut clock = LiveClock::starting_at(0, true, 60.0);
        clock.next(start, REAL_TIME);
        clock.next(start, REAL_TIME);
        clock
    }

    fn time_of(clock: &LiveClock) -> i64 {
        clock.current().current_time_in_nanoseconds
    }

    /// The first frame is frame 0, at the start time, however long since the clock was made.
    #[test]
    fn the_first_frame_is_frame_0() {
        let mut clock = LiveClock::starting_at(7, true, 60.0);
        assert_eq!(
            clock.next(Instant::now(), REAL_TIME),
            Clock::starting_at(7, 60.0)
        );
    }

    /// The real time is capped before the speed scales it: at x4, a frame moves 4 times its real
    /// time, and a hitch 4 times the cap.
    #[test]
    fn the_speed_scales_the_capped_real_time() {
        let start = Instant::now();
        let mut clock = playing(start);
        let x4 = PlaybackSpeed::new(4.0).unwrap();
        assert_eq!(clock.next(start + FRAME, x4).frame_delta, 4 * FRAME);
        let hitch = clock.next(start + FRAME + 2 * SECOND, x4);
        assert_eq!(hitch.frame_delta, 4 * LiveClock::MAX_REAL_FRAME_DELTA);
    }

    /// Paused, frames give the same clock; resuming does not count the pause.
    #[test]
    fn a_pause_holds_and_resumes_where_it_was() {
        let start = Instant::now();
        let mut clock = playing(start);
        clock.set_playing(false);
        let paused = clock.current();
        assert_eq!(clock.next(start + SECOND, REAL_TIME), paused);
        clock.set_playing(true);
        clock.next(start + 10 * SECOND, REAL_TIME);
        clock.next(start + 10 * SECOND + FRAME, REAL_TIME);
        assert_eq!(
            time_of(&clock),
            paused.current_time_in_nanoseconds + DurationValue::from_duration(FRAME).0
        );
    }

    /// Paused, a step forward moves by the change, uncapped; a step backward jumps, once.
    #[test]
    fn a_step_forward_moves_and_a_step_backward_jumps() {
        let start = Instant::now();
        let mut clock = playing(start);
        clock.set_playing(false);
        let before = time_of(&clock);
        clock.step_to(before + 3_000_000_000);
        let stepped = clock.next(start + FRAME, REAL_TIME);
        assert_eq!(stepped.frame_delta, 3 * SECOND);
        assert!(!stepped.time_jump);

        clock.step_to(before);
        let jumped = clock.next(start + 2 * FRAME, REAL_TIME);
        assert_eq!(jumped.current_time_in_nanoseconds, before);
        assert!(jumped.time_jump);
        assert_eq!(jumped.step_index, stepped.step_index + 1);
        assert_eq!(clock.next(start + 3 * FRAME, REAL_TIME), jumped);
    }

    /// Playing, the frame a jump lands on is given as it is, telling the jump; the frame after
    /// moves on from it.
    #[test]
    fn a_jump_is_given_then_moved_on_from() {
        let start = Instant::now();
        let mut clock = playing(start);
        clock.jump_to(-1_000_000_000);
        let jumped = clock.next(start + FRAME, REAL_TIME);
        assert!(jumped.time_jump);
        assert_eq!(jumped.current_time_in_nanoseconds, -1_000_000_000);
        let after = clock.next(start + 2 * FRAME, REAL_TIME);
        assert!(!after.time_jump);
        assert!(after.current_time_in_nanoseconds > -1_000_000_000);
    }

    /// A paused clock's frame 0 is given once: playing then moves on from it rather than giving
    /// it again.
    #[test]
    fn playing_after_a_paused_frame_0_moves_on() {
        let start = Instant::now();
        let mut clock = LiveClock::starting_at(0, false, 60.0);
        let frame_0 = clock.next(start, REAL_TIME);
        assert_eq!(clock.next(start + FRAME, REAL_TIME), frame_0);
        clock.set_playing(true);
        assert_eq!(clock.next(start + 2 * FRAME, REAL_TIME).frame_index, 1);
    }

    /// Following a played position, a frame moves by how far it got, a hitch's whole jump
    /// included, and a position behind holds the time.
    #[test]
    fn following_moves_by_the_position_never_back() {
        let start = Instant::now();
        let mut clock = playing(start);
        let at = time_of(&clock);
        let followed = clock.next_following(start + FRAME, at + 2_000_000_000);
        assert_eq!(followed.frame_delta, 2 * SECOND, "uncapped");
        let held = clock.next_following(start + 2 * FRAME, at);
        assert_eq!(
            held, followed,
            "a time heard behind holds the frame: no step"
        );
        assert_eq!(time_of(&clock), at + 2_000_000_000);
    }

    /// The frame a jump lands on is given as it is while following too.
    #[test]
    fn following_gives_a_jump_first() {
        let start = Instant::now();
        let mut clock = playing(start);
        clock.jump_to(5_000_000_000);
        let jumped = clock.next_following(start + FRAME, 0);
        assert!(jumped.time_jump);
        assert_eq!(jumped.current_time_in_nanoseconds, 5_000_000_000);
    }

    /// Each move is told once, where it went; playing moves nothing to tell.
    #[test]
    fn a_move_is_told_once() {
        let start = Instant::now();
        let mut clock = LiveClock::starting_at(7, true, 60.0);
        assert_eq!(clock.take_moved_to(), Some(7), "where it starts");
        assert_eq!(clock.take_moved_to(), None);
        clock.next(start, REAL_TIME);
        clock.next(start + FRAME, REAL_TIME);
        assert_eq!(clock.take_moved_to(), None);
        clock.step_to(time_of(&clock) + 1_000_000_000);
        assert_eq!(clock.take_moved_to(), Some(clock.time_in_nanoseconds()));
        clock.jump_to(3);
        clock.restart();
        assert_eq!(clock.take_moved_to(), Some(0));
    }

    #[test]
    fn a_speed_is_positive_and_finite() {
        for refused in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(PlaybackSpeed::new(refused).is_err(), "{refused}");
        }
        assert!(serde_json::from_str::<PlaybackSpeed>("-1.0").is_err());
        assert_eq!(
            serde_json::from_str::<PlaybackSpeed>("0.5").unwrap().get(),
            0.5
        );
    }
}
