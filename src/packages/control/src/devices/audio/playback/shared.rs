use super::AudioEnding;
use super::timeline_ring::TimelineRing;
use crate::AudioSnapshot;
use media::{DECODED_SAMPLE_RATE_IN_HERTZ, decoded_sample_at};
use slots::audio_sample_count;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use utils::lock;
use web_time::Instant;

/// How many frames of the timeline a second of real time plays at speed 1.
pub(super) const FRAMES_PER_SECOND: f64 = DECODED_SAMPLE_RATE_IN_HERTZ as f64;

/// What the output stream, the read-ahead and the frame share: the decoded frames around the
/// played position, and that position, all in frames of the playback's timeline (the clock's time
/// at [`FRAMES_PER_SECOND`]). Atomics, and a lock held only to copy frames, so the output's
/// real-time callback never waits long.
pub(super) struct PlaybackShared {
    pub(super) ring: Mutex<TimelineRing>,
    /// The next frame the output plays, as an `f64`'s bits - fractional, the varispeed reading
    /// between frames: moved by the output's callback as it plays, set by a seek.
    position: AtomicU64,
    playing: AtomicBool,
    /// How many seconds of the timeline a second of real time plays, as an `f64`'s bits.
    speed: AtomicU64,
    /// How much of the audio behind the position its readers read.
    history_in_nanoseconds: AtomicU64,
    /// Whether the file loops past its end: else silence plays there.
    loops: AtomicBool,
    /// Whether an output stream plays it: else nothing moves the position but a seek.
    stream_open: AtomicBool,
    /// When the output's last callback ran, in nanoseconds since `epoch`, plus one: 0 before the
    /// first, and for a stand-in, whose position moves only when a test says.
    last_callback: AtomicU64,
    /// How far the last callback moved the position, as an `f64`'s bits: what it gave the device,
    /// heard as the time since it passes.
    last_advance: AtomicU64,
    /// How long what a callback gives the device takes to be heard, as the stream reports it.
    latency_in_nanoseconds: AtomicU64,
    epoch: Instant,
}

impl PlaybackShared {
    pub(super) fn new() -> Self {
        Self {
            ring: Mutex::new(TimelineRing::new(1)),
            position: AtomicU64::new(0.0_f64.to_bits()),
            playing: AtomicBool::new(false),
            speed: AtomicU64::new(1.0_f64.to_bits()),
            history_in_nanoseconds: AtomicU64::new(0),
            loops: AtomicBool::new(true),
            stream_open: AtomicBool::new(false),
            last_callback: AtomicU64::new(0),
            last_advance: AtomicU64::new(0.0_f64.to_bits()),
            latency_in_nanoseconds: AtomicU64::new(0),
            epoch: Instant::now(),
        }
    }

    pub(super) fn position(&self) -> f64 {
        f64::from_bits(self.position.load(Ordering::Acquire))
    }

    /// Moves the position to `time_in_nanoseconds`: between two frames, as the time falls, not
    /// rounded to one as a window's end is (`media::decoded_sample_at`), which would move the
    /// clock following the position by a fraction of a frame.
    pub(super) fn seek(&self, time_in_nanoseconds: i64) {
        let frame = time_in_nanoseconds as f64 * FRAMES_PER_SECOND / 1e9;
        self.position.store(frame.to_bits(), Ordering::Release);
    }

    /// The output callback's move from `from`, read at its start, to `to`: lost when a seek came
    /// meanwhile, which wins.
    pub(super) fn advance(&self, from: f64, to: f64) {
        let _ = self.position.compare_exchange(
            from.to_bits(),
            to.to_bits(),
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    pub(super) fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }

    pub(super) fn set_playing(&self, playing: bool) {
        self.playing.store(playing, Ordering::Relaxed);
    }

    pub(super) fn speed(&self) -> f64 {
        f64::from_bits(self.speed.load(Ordering::Relaxed))
    }

    pub(super) fn set_speed(&self, speed: f64) {
        self.speed.store(speed.to_bits(), Ordering::Relaxed);
    }

    pub(super) fn history(&self) -> Duration {
        Duration::from_nanos(self.history_in_nanoseconds.load(Ordering::Relaxed))
    }

    pub(super) fn set_history(&self, history: Duration) {
        let nanoseconds = u64::try_from(history.as_nanos()).unwrap_or(u64::MAX);
        self.history_in_nanoseconds
            .store(nanoseconds, Ordering::Relaxed);
    }

    pub(super) fn ending(&self) -> AudioEnding {
        if self.loops.load(Ordering::Relaxed) {
            AudioEnding::Loop
        } else {
            AudioEnding::Silence
        }
    }

    pub(super) fn set_ending(&self, ending: AudioEnding) {
        let loops = match ending {
            AudioEnding::Loop => true,
            AudioEnding::Silence => false,
        };
        self.loops.store(loops, Ordering::Relaxed);
    }

    pub(super) fn set_stream_open(&self, open: bool) {
        self.stream_open.store(open, Ordering::Release);
        if !open {
            self.last_callback.store(0, Ordering::Relaxed);
        }
    }

    /// What a callback tells besides moving the position: when it ran - `None` for a stand-in -,
    /// by how much it moved it, and the stream's latency. Allocates nothing.
    pub(super) fn record_callback(&self, at: Option<Instant>, advance: f64, latency: Duration) {
        let at = at.map_or(0, |at| {
            u64::try_from(at.saturating_duration_since(self.epoch).as_nanos())
                .unwrap_or(u64::MAX - 1)
                + 1
        });
        self.last_callback.store(at, Ordering::Relaxed);
        self.last_advance
            .store(advance.to_bits(), Ordering::Relaxed);
        let latency = u64::try_from(latency.as_nanos()).unwrap_or(u64::MAX);
        self.latency_in_nanoseconds
            .store(latency, Ordering::Relaxed);
    }

    /// The time heard at `now`, while an output stream plays: the start of what its last callback
    /// gave the device, moved on by the time passed since - never past what that callback gave -,
    /// then back by the stream's latency. `None` while nothing plays it: paused, or no output
    /// stream.
    pub(super) fn heard_time_in_nanoseconds(&self, now: Instant) -> Option<i64> {
        if !self.is_playing() || !self.stream_open.load(Ordering::Acquire) {
            return None;
        }
        let since_callback = match self.last_callback.load(Ordering::Relaxed) {
            // A stand-in's device has played all it was given.
            0 => Duration::MAX,
            at => now.saturating_duration_since(self.epoch + Duration::from_nanos(at - 1)),
        };
        let latency = Duration::from_nanos(self.latency_in_nanoseconds.load(Ordering::Relaxed));
        let last_advance = f64::from_bits(self.last_advance.load(Ordering::Relaxed));
        Some(heard_frame_to_nanoseconds(
            self.position(),
            since_callback,
            last_advance,
            latency,
            self.speed(),
        ))
    }

    /// The `history` of audio ending at `end_in_nanoseconds` on the timeline, as the role hears
    /// it, and whether it is all decoded: else it is silence where the read-ahead did not get yet.
    pub(super) fn snapshot(
        &self,
        end_in_nanoseconds: i64,
        history: Duration,
    ) -> (AudioSnapshot, bool) {
        let count = audio_sample_count(history, FRAMES_PER_SECOND);
        let end = decoded_sample_at(end_in_nanoseconds);
        let first = end - count as i64;
        // Allocated outside the lock, which the output's callback waits on.
        let mut channels = std::array::from_fn(|_| vec![0.0; count]);
        let decoded = {
            let ring = lock(&self.ring);
            ring.read_window(first, &mut channels);
            let (start, held_end) = ring.held();
            start <= first && end <= held_end
        };
        let snapshot = AudioSnapshot {
            channels,
            sample_rate_in_hertz: FRAMES_PER_SECOND,
        };
        (snapshot, decoded)
    }
}

/// The time heard, in nanoseconds: `position` - the frame after the last given to the device -
/// back by `last_advance`, what that last callback gave, to where it started; moved on by
/// `since_callback` of real time at `speed`, at most by `last_advance`; then back by `latency`.
fn heard_frame_to_nanoseconds(
    position: f64,
    since_callback: Duration,
    last_advance: f64,
    latency: Duration,
    speed: f64,
) -> i64 {
    let frames_per_real_second = speed * FRAMES_PER_SECOND;
    let moved_on = (since_callback.as_secs_f64() * frames_per_real_second).min(last_advance);
    let heard = position - last_advance + moved_on - latency.as_secs_f64() * frames_per_real_second;
    (heard * 1e9 / FRAMES_PER_SECOND).round() as i64
}

/// The file's frame playing at the timeline's frame `frame`, `ending` saying what plays past its
/// `length` frames - when known - and before its start: with [`AudioEnding::Loop`], the file again
/// and again, each loop starting at a multiple of its length; with [`AudioEnding::Silence`], or
/// while the length is unknown, the file once from frame 0. Returns where its loop starts on the
/// timeline, and the file's frame.
pub(super) fn loop_start_and_file_frame(
    frame: i64,
    ending: AudioEnding,
    length: Option<i64>,
) -> (i64, i64) {
    match (ending, length.filter(|length| *length > 0)) {
        (AudioEnding::Loop, Some(length)) => {
            (frame.div_euclid(length) * length, frame.rem_euclid(length))
        }
        (AudioEnding::Loop, None) | (AudioEnding::Silence, _) => (0, frame),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    /// What the device heard starts where the last callback's buffer started, lagging it by its
    /// latency; between two callbacks, the time passed moves it on, never past what the last one
    /// gave.
    #[test]
    fn the_heard_time_follows_the_callbacks_and_the_latency() {
        let position = FRAMES_PER_SECOND * 10.0;
        // A callback of 10 ms.
        let at = |since, latency| {
            heard_frame_to_nanoseconds(position, since, 480.0, latency, 1.0) as f64 / 1e9
        };
        assert!((at(Duration::ZERO, Duration::ZERO) - 9.99).abs() < 1e-9);
        assert!((at(Duration::ZERO, SECOND / 100) - 9.98).abs() < 1e-9);
        assert!((at(Duration::from_millis(5), Duration::ZERO) - 9.995).abs() < 1e-9);
        assert!(
            (at(SECOND, Duration::ZERO) - 10.0).abs() < 1e-9,
            "a stalled stream is not heard past what it was given"
        );
    }

    /// At 2x, the latency is twice as much of the timeline.
    #[test]
    fn the_latency_scales_with_the_speed() {
        let heard = heard_frame_to_nanoseconds(0.0, Duration::ZERO, 0.0, SECOND / 10, 2.0);
        assert_eq!(heard, -200_000_000);
    }

    /// Looping, the timeline wraps onto the file, before its start too; else, or while its length
    /// is unknown, it plays once.
    #[test]
    fn a_timeline_frame_maps_onto_the_file() {
        let length = Some(100);
        let map = loop_start_and_file_frame;
        assert_eq!(map(250, AudioEnding::Loop, length), (200, 50));
        assert_eq!(map(-10, AudioEnding::Loop, length), (-100, 90));
        assert_eq!(map(250, AudioEnding::Silence, length), (0, 250));
        assert_eq!(map(250, AudioEnding::Loop, None), (0, 250));
        assert_eq!(map(250, AudioEnding::Loop, Some(0)), (0, 250));
    }
}
