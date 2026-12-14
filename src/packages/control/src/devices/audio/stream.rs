//! What a cpal stream's error callback, on the audio thread, leaves for the task watching it - the
//! capture's and the playback's alike.

use super::DeviceStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use utils::{Error, lock};
use web_time::Instant;

/// Which way a stream's samples go: what its problems name, and the fixes they offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Input,
    Output,
}

impl Direction {
    fn name(self) -> &'static str {
        match self {
            Direction::Input => "audio input",
            Direction::Output => "audio output",
        }
    }
}

/// Atomics, and a lock taken only on a real problem: nothing there may wait, or format a log
/// line, or it causes the very dropouts it would report.
pub(super) struct StreamEvents {
    direction: Direction,
    /// What stopped the stream - its device unplugged, another app taking it: the watching task
    /// then drops it and opens the device again. `None` while it works.
    problem: Mutex<Option<Error>>,
    /// Samples lost since the task last read it: the machine was too busy to move them in time.
    dropouts: AtomicU64,
    /// The system switched the device, and the stream followed it.
    rerouted: AtomicBool,
    /// The system refused the audio thread real-time priority.
    realtime_denied: AtomicBool,
}

impl StreamEvents {
    pub(super) fn new(direction: Direction) -> Self {
        Self {
            direction,
            problem: Mutex::default(),
            dropouts: AtomicU64::new(0),
            rerouted: AtomicBool::new(false),
            realtime_denied: AtomicBool::new(false),
        }
    }

    /// On the audio thread: what needs no action is counted or flagged, for the task to log; a
    /// real problem is kept for the app to show.
    pub(super) fn record(&self, error: cpal::Error) {
        match error.kind() {
            cpal::ErrorKind::Xrun => {
                self.dropouts.fetch_add(1, Ordering::Relaxed);
            }
            // cpal followed the new default device itself. A kind it added, removed and re-added
            // across 0.18.x.
            cpal::ErrorKind::DeviceChanged => self.rerouted.store(true, Ordering::Relaxed),
            cpal::ErrorKind::RealtimeDenied => self.realtime_denied.store(true, Ordering::Relaxed),
            _ => *lock(&self.problem) = Some(stream_problem(error, self.direction)),
        }
    }

    pub(super) fn problem(&self) -> Option<Error> {
        lock(&self.problem).clone()
    }

    /// Diagnostics, at `info`: worth having in every log, since a report of jittery
    /// audio-reactive visuals or of a crackling song is explained by them, and rare - a burst of
    /// dropouts is one line.
    fn log(&self, dropouts: &mut DropoutTally) {
        let what = self.direction.name();
        if self.rerouted.swap(false, Ordering::Relaxed) {
            tracing::info!("{what}: the system switched the device, and the stream followed it");
        }
        if self.realtime_denied.swap(false, Ordering::Relaxed) {
            tracing::info!(
                "{what}: the system refused the audio thread real-time priority, so dropouts are likelier under load"
            );
        }
        let new_dropouts = self.dropouts.swap(0, Ordering::Relaxed);
        if let Some((count, over)) = dropouts.record(new_dropouts, Instant::now()) {
            tracing::info!(
                "{what}: {count} dropouts in the last {:.0} s - samples lost while the machine was too busy to move them",
                over.as_secs_f64()
            );
        }
    }
}

/// A cpal stream, running until dropped: the capture's or the playback's.
pub(super) struct OpenStream {
    _stream: cpal::Stream,
    events: Arc<StreamEvents>,
    device_name: String,
    dropouts: DropoutTally,
}

impl OpenStream {
    /// `stream` of the device `device_name`, whose error callback records into `events`.
    pub(super) fn new(
        stream: cpal::Stream,
        events: Arc<StreamEvents>,
        device_name: String,
    ) -> Self {
        Self {
            _stream: stream,
            events,
            device_name,
            dropouts: DropoutTally::default(),
        }
    }
}

impl DeviceStream for OpenStream {
    fn device_name(&self) -> &str {
        &self.device_name
    }

    fn problem(&self) -> Option<Error> {
        self.events.problem()
    }

    fn log_events(&mut self) {
        self.events.log(&mut self.dropouts);
    }
}

/// How long dropouts are counted before they are logged as one line.
const DROPOUT_WINDOW: Duration = Duration::from_secs(5);

/// Dropouts counted over a few seconds, so a burst of them is one log line.
#[derive(Default)]
struct DropoutTally {
    count: u64,
    /// When the first dropout not logged yet came.
    since: Option<Instant>,
}

impl DropoutTally {
    /// Adds `new_dropouts`. Once [`DROPOUT_WINDOW`] has passed since the first one not logged
    /// yet, returns how many came, and over how long.
    fn record(&mut self, new_dropouts: u64, now: Instant) -> Option<(u64, Duration)> {
        if new_dropouts > 0 {
            self.count += new_dropouts;
            self.since.get_or_insert(now);
        }
        let over = now.saturating_duration_since(self.since?);
        if over < DROPOUT_WINDOW {
            return None;
        }
        self.since = None;
        Some((std::mem::take(&mut self.count), over))
    }
}

/// A stream error that stops the stream, as the user sees it, with what to do about it.
fn stream_problem(error: cpal::Error, direction: Direction) -> Error {
    let fix = match (error.kind(), direction) {
        (cpal::ErrorKind::PermissionDenied, Direction::Input) => {
            "allow this app to use the microphone in your system's privacy settings"
        }
        (cpal::ErrorKind::PermissionDenied, Direction::Output) => {
            "allow this app to play sound in your system's settings"
        }
        (cpal::ErrorKind::DeviceBusy, _) => "close the other app using it, or pick another device",
        (cpal::ErrorKind::DeviceNotAvailable, _) => "connect it again: it reopens on its own",
        (_, Direction::Input) => "pick another audio input device",
        (_, Direction::Output) => "make another device the system's default audio output",
    };
    Error::from(error)
        .context(format!("the {} stopped", direction.name()))
        .fix(fix)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the user can't act on is counted or flagged, never shown; what they can is a problem
    /// that says what to do.
    #[test]
    fn only_a_stream_error_the_user_can_act_on_is_a_problem() {
        let events = StreamEvents::new(Direction::Input);
        for ignored in [
            cpal::ErrorKind::DeviceChanged,
            cpal::ErrorKind::Xrun,
            cpal::ErrorKind::Xrun,
            cpal::ErrorKind::RealtimeDenied,
        ] {
            events.record(cpal::Error::new(ignored));
        }
        assert!(events.problem().is_none());
        assert_eq!(events.dropouts.load(Ordering::Relaxed), 2);
        assert!(events.rerouted.load(Ordering::Relaxed));

        events.record(cpal::Error::new(cpal::ErrorKind::PermissionDenied));
        let denied = events.problem().unwrap();
        assert_eq!(denied.kind(), utils::ErrorKind::User);
        assert!(!denied.fixes().is_empty());
    }

    /// A burst of dropouts is one line, once the window has passed.
    #[test]
    fn dropouts_are_counted_over_a_window() {
        let start = Instant::now();
        let mut tally = DropoutTally::default();
        assert_eq!(tally.record(0, start), None, "nothing to log");
        assert_eq!(tally.record(3, start), None);
        assert_eq!(tally.record(2, start + Duration::from_secs(1)), None);
        let (count, over) = tally.record(0, start + DROPOUT_WINDOW).unwrap();
        assert_eq!((count, over), (5, DROPOUT_WINDOW));
        assert_eq!(
            tally.record(0, start + DROPOUT_WINDOW * 3),
            None,
            "logged once"
        );
    }
}
