//! The capture of an audio input device through cpal: its stream runs on cpal's real-time thread,
//! which only writes into a [`Ring`]. See `56-ISF Audio.md`.

use super::{AudioDevice, AudioInputChoice, Capture, Ring};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use utils::{
    Error, OptionExt, Result, ResultExt, debug_assert_off_ui_thread, lock, unsupported_error,
    user_error,
};
use web_time::Instant;

/// An input device captured for as long as it lives.
pub(super) struct AudioCapture {
    _stream: cpal::Stream,
    ring: Ring,
    events: Arc<StreamEvents>,
    device_name: String,
    dropouts: DropoutTally,
}

/// What the stream's error callback, on the audio thread, leaves for the
/// watching task to read. Atomics, and a lock taken only on a real problem:
/// nothing there may wait, or format a log line, or it causes the very
/// dropouts it would report.
#[derive(Default)]
struct StreamEvents {
    /// What stopped the capture - its device unplugged, another app taking it: the watching task
    /// then drops it and opens the device again. `None` while it works.
    problem: Mutex<Option<Error>>,
    /// Samples lost since the task last read it: the machine was too busy
    /// to collect them in time.
    dropouts: AtomicU64,
    /// The system switched the input device, and the stream followed it.
    rerouted: AtomicBool,
    /// The system refused the audio thread real-time priority.
    realtime_denied: AtomicBool,
}

/// The system's input devices.
pub(super) fn input_devices() -> Result<Vec<AudioDevice>> {
    debug_assert_off_ui_thread("listing the audio input devices");
    Ok(listed_input_devices(&cpal::default_host())?
        .map(|(device, _)| device)
        .collect())
}

/// `host`'s input devices, each with what a user picks it by.
fn listed_input_devices(
    host: &cpal::Host,
) -> Result<impl Iterator<Item = (AudioDevice, cpal::Device)>> {
    let devices = host
        .input_devices()
        .context("could not list the audio input devices")?;
    // A device whose name can't be read has nothing to show it by.
    Ok(devices.filter_map(|device| {
        let described = AudioDevice {
            id: device.id().ok().map(|id| id.to_string()),
            name: name_of(&device)?,
        };
        Some((described, device))
    }))
}

impl AudioCapture {
    /// Slow - it enumerates the devices, then opens one (50-500 ms): never on the UI thread. Its
    /// ring keeps `history` per channel at first.
    pub(super) fn open(choice: &AudioInputChoice, history: Duration) -> Result<Self> {
        debug_assert_off_ui_thread("opening an audio input device");
        let host = cpal::default_host();
        let device = match choice {
            AudioInputChoice::Default => host
                .default_input_device()
                .context("no default audio input device")
                .fix("connect a microphone or another audio input")?,
            AudioInputChoice::Device(wanted) => wanted.find_among(listed_input_devices(&host)?)?,
        };
        let device_name = name_of(&device).unwrap_or_else(|| "the default audio input".to_owned());
        let (stream, ring, events) = open_stream(&device, history)
            .with_context(|| format!("could not open the audio input '{device_name}'"))
            .fix("pick another audio input")?;
        Ok(Self {
            _stream: stream,
            ring,
            events,
            device_name,
            dropouts: DropoutTally::default(),
        })
    }
}

impl Capture for AudioCapture {
    fn ring(&self) -> Ring {
        self.ring.clone()
    }

    fn device_name(&self) -> &str {
        &self.device_name
    }

    fn problem(&self) -> Option<Error> {
        lock(&self.events.problem).clone()
    }

    /// Diagnostics, at `info`: worth having in every log, since a report of
    /// jittery audio-reactive visuals is explained by them, and rare - a
    /// burst of dropouts is one line.
    fn log_events(&mut self) {
        if self.events.rerouted.swap(false, Ordering::Relaxed) {
            tracing::info!(
                "audio input: the system switched the input device, and the capture followed it"
            );
        }
        if self.events.realtime_denied.swap(false, Ordering::Relaxed) {
            tracing::info!(
                "audio input: the system refused the audio thread real-time priority, so dropouts are likelier under load"
            );
        }
        let new_dropouts = self.events.dropouts.swap(0, Ordering::Relaxed);
        if let Some((count, over)) = self.dropouts.record(new_dropouts, Instant::now()) {
            tracing::info!(
                "audio input: {count} dropouts in the last {:.0} s - samples lost while the machine was too busy to collect them",
                over.as_secs_f64()
            );
        }
    }
}

/// The capture of `device`, its ring holding `history` at first.
fn open_stream(
    device: &cpal::Device,
    history: Duration,
) -> Result<(cpal::Stream, Ring, Arc<StreamEvents>)> {
    let config = device.default_input_config()?;
    if config.channels() == 0 {
        return Err(user_error!("the audio input has no channel"));
    }
    let ring = Ring::new(config.channels().into(), config.sample_rate(), history);
    let events = Arc::new(StreamEvents::default());
    let stream = build_stream(device, &config, ring.clone(), events.clone())?;
    Ok((stream, ring, events))
}

fn build_stream(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    ring: Ring,
    events: Arc<StreamEvents>,
) -> Result<cpal::Stream> {
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            config.config(),
            move |data: &[f32], _: &cpal::InputCallbackInfo| ring.write_interleaved(data),
            move |error: cpal::Error| events.record(error),
            None,
        )?,
        format => {
            return Err(unsupported_error!(
                "the audio input's sample format {format:?} (only 32-bit float is supported)"
            )
            .fix("pick another audio input device"));
        }
    };
    stream.play()?;
    Ok(stream)
}

impl StreamEvents {
    /// On the audio thread: what needs no action is counted or flagged, for
    /// the task to log; a real problem is kept for the app to show.
    fn record(&self, error: cpal::Error) {
        match error.kind() {
            cpal::ErrorKind::Xrun => {
                self.dropouts.fetch_add(1, Ordering::Relaxed);
            }
            // cpal followed the new default device itself. A kind it added,
            // removed and re-added across 0.18.x.
            cpal::ErrorKind::DeviceChanged => self.rerouted.store(true, Ordering::Relaxed),
            cpal::ErrorKind::RealtimeDenied => self.realtime_denied.store(true, Ordering::Relaxed),
            _ => *lock(&self.problem) = Some(stream_problem(error)),
        }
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
    /// Adds `new_dropouts`. Once [`DROPOUT_WINDOW`] has passed since the
    /// first one not logged yet, returns how many came, and over how long.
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

/// A stream error that stops the capture, as the user sees it, with what
/// to do about it.
fn stream_problem(error: cpal::Error) -> Error {
    let fix = match error.kind() {
        cpal::ErrorKind::PermissionDenied => {
            "allow this app to use the microphone in your system's privacy settings"
        }
        cpal::ErrorKind::DeviceBusy => "close the other app using it, or pick another device",
        cpal::ErrorKind::DeviceNotAvailable => "connect it again: it reopens on its own",
        _ => "pick another audio input device",
    };
    Error::from(error)
        .context("the audio input stopped")
        .fix(fix)
}

/// `device`'s name, `None` when it can't be read.
fn name_of(device: &cpal::Device) -> Option<String> {
    device
        .description()
        .ok()
        .map(|description| description.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the user can't act on is counted or flagged, never shown; what
    /// they can is a problem that says what to do.
    #[test]
    fn only_a_stream_error_the_user_can_act_on_is_a_problem() {
        let events = StreamEvents::default();
        for ignored in [
            cpal::ErrorKind::DeviceChanged,
            cpal::ErrorKind::Xrun,
            cpal::ErrorKind::Xrun,
            cpal::ErrorKind::RealtimeDenied,
        ] {
            events.record(cpal::Error::new(ignored));
        }
        assert!(lock(&events.problem).is_none());
        assert_eq!(events.dropouts.load(Ordering::Relaxed), 2);
        assert!(events.rerouted.load(Ordering::Relaxed));

        events.record(cpal::Error::new(cpal::ErrorKind::PermissionDenied));
        let denied = lock(&events.problem).clone().unwrap();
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
