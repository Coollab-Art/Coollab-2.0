use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use utils::{Error, OptionExt, ResultExt, lock, unsupported_error};
use utils::{Result, unsupported_in_browser};
use web_time::Instant;

/// Captures audio from an input device. The capture runs on a separate high-priority
/// thread managed by cpal, writing into a ring buffer read from the main thread.
/// See `56-ISF Audio.md`.
pub struct AudioCapture {
    /// Captures for as long as it lives. `None` only in a unit test's
    /// capture of no device.
    stream: Option<cpal::Stream>,
    buffer: Arc<Mutex<AudioBuffer>>,
    version: Arc<AtomicU64>,
    events: Arc<StreamEvents>,
    /// The device it captures, to find it again once lost.
    device: AudioDeviceInfo,
    sample_rate_in_hertz: u32,
    dropouts: DropoutTally,
}

/// What the stream's error callback, on the audio thread, leaves for the
/// frame to read. Atomics, and a lock taken only on a real failure: nothing
/// there may wait, or format a log line, or it causes the very dropouts it
/// would report.
#[derive(Default)]
struct StreamEvents {
    device_lost: AtomicBool,
    /// Why the capture is not working right now: what the stream reported
    /// last, or why reconnecting failed. `None` while it works.
    failure: Mutex<Option<Error>>,
    /// Samples lost since the frame last read it: the machine was too busy
    /// to collect them in time.
    dropouts: AtomicU64,
    /// The system switched the input device, and the stream followed it.
    rerouted: AtomicBool,
    /// The system refused the audio thread real-time priority.
    realtime_denied: AtomicBool,
}

#[derive(Debug)]
struct AudioBuffer {
    /// Per-channel ring buffer of raw samples (typically in [-1, 1] range).
    channels: Vec<Vec<f32>>,
    write_pos: usize,
    /// Total number of samples written (for knowing how much of the ring buffer is valid).
    total_written: usize,
    capacity: usize,
}

impl AudioBuffer {
    fn new(channel_count: u32, capacity: usize) -> Self {
        // The ring's positions wrap modulo its capacity, so never zero.
        let capacity = capacity.max(1);
        Self {
            channels: (0..channel_count).map(|_| vec![0.0; capacity]).collect(),
            write_pos: 0,
            total_written: 0,
            capacity,
        }
    }

    fn write_interleaved(&mut self, data: &[f32]) {
        let channel_count = self.channels.len();
        for (i, &sample) in data.iter().enumerate() {
            let channel = i % channel_count;
            #[expect(
                clippy::indexing_slicing,
                reason = "`channel` is below the channel count, and `write_pos` below `capacity`, every channel's length"
            )]
            {
                self.channels[channel][self.write_pos] = sample;
            }
            if channel == channel_count - 1 {
                self.write_pos = (self.write_pos + 1) % self.capacity;
                self.total_written = (self.total_written + 1).min(self.capacity);
            }
        }
    }

    /// Grow the ring buffer to a new capacity, preserving existing samples.
    fn grow_if_necessary(&mut self, new_capacity: usize) {
        if new_capacity <= self.capacity {
            return;
        }
        // At most `capacity`: the samples still in the ring.
        let available = self.total_written;
        let start = (self.write_pos + self.capacity - available) % self.capacity;
        for channel in &mut self.channels {
            // Copy existing samples into the beginning of the new buffer, in order
            *channel = channel
                .iter()
                .cycle()
                .skip(start)
                .take(available)
                .copied()
                .chain(std::iter::repeat(0.0))
                .take(new_capacity)
                .collect();
        }
        self.write_pos = available;
        self.capacity = new_capacity;
    }

    /// Returns the latest `count` samples per channel, oldest first.
    /// If fewer samples have been written than requested, the beginning is zero-padded.
    /// Returns a copy (not an iterator) so the mutex is released immediately
    /// and the audio callback thread can keep writing.
    fn latest_samples(&self, count: usize) -> Vec<Vec<f32>> {
        let to_read = count.min(self.total_written);
        let start = (self.write_pos + self.capacity - to_read) % self.capacity;
        self.channels
            .iter()
            .map(|channel| {
                std::iter::repeat_n(0.0, count - to_read)
                    .chain(channel.iter().cycle().skip(start).take(to_read).copied())
                    .collect()
            })
            .collect()
    }
}

impl std::fmt::Debug for AudioCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioCapture")
            .field("buffer_size", &self.buffer_size())
            .field("sample_rate_in_hertz", &self.sample_rate_in_hertz)
            .field("has_stream", &self.stream.is_some())
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct AudioDeviceInfo {
    pub name: String,
    id: cpal::DeviceId,
}

/// Which device [`AudioCapture::open`] opens.
#[derive(Clone, Debug)]
pub(crate) enum DeviceChoice {
    /// The system's default input.
    Default,
    /// That one: picked by the user, or a capture's lost device.
    Picked(AudioDeviceInfo),
}

/// Attached to the error of an open whose picked device is not connected:
/// a lost device not back yet, which is no new failure.
#[derive(Debug)]
pub(crate) struct DeviceNotConnected;

/// The audio callback's work, on the device's real-time thread: it must never
/// allocate (`the_audio_callback_allocates_nothing`), and holds the buffer's
/// lock only to copy the samples in.
fn store_samples(buffer: &Mutex<AudioBuffer>, version: &AtomicU64, data: &[f32]) {
    lock(buffer).write_interleaved(data);
    version.fetch_add(1, Ordering::Relaxed);
}

impl AudioCapture {
    /// A device whose id can't be read is left out: it couldn't be found
    /// again to open it.
    pub fn list_input_devices() -> Result<Vec<AudioDeviceInfo>> {
        let devices = cpal::default_host()
            .input_devices()
            .context("could not list the audio input devices")?;
        Ok(devices
            .filter_map(|device| {
                Some(AudioDeviceInfo {
                    name: device_name(&device),
                    id: device.id().ok()?,
                })
            })
            .collect())
    }

    /// `None` while the device is disconnected.
    pub fn current_device_name(&self) -> Option<&str> {
        (!self.is_device_lost()).then_some(self.device.name.as_str())
    }

    /// The device it captures.
    pub(crate) fn device(&self) -> &AudioDeviceInfo {
        &self.device
    }

    /// Whether its device was disconnected: it captures nothing until a
    /// capture of the same device replaces it.
    pub(crate) fn is_device_lost(&self) -> bool {
        self.events.device_lost.load(Ordering::Relaxed)
    }

    /// Why the capture is not working right now, while it isn't.
    pub fn failure(&self) -> Option<Error> {
        lock(&self.events.failure).clone()
    }

    /// Replaces why the capture is not working: why its lost device could
    /// not be opened again.
    pub(crate) fn set_failure(&self, failure: Error) {
        *lock(&self.events.failure) = Some(failure);
    }

    /// Slow - it enumerates the devices, then opens one (50-500 ms): never on
    /// the UI thread. `buffer_duration` determines the number of samples to
    /// keep per channel in the ring buffer; `version` is what the audio
    /// callback moves whenever samples arrive.
    pub(crate) fn open(
        choice: &DeviceChoice,
        buffer_duration: Duration,
        version: Arc<AtomicU64>,
    ) -> Result<Self> {
        // TODO(Web) capture through `getUserMedia`: cpal's WebAudio host is output only.
        if cfg!(target_arch = "wasm32") {
            return Err(unsupported_in_browser!("Audio input"));
        }
        let device = match choice {
            DeviceChoice::Default => cpal::default_host()
                .default_input_device()
                .context("no default audio input device")
                .map_err(|error| error.fix("connect a microphone or another audio input"))?,
            DeviceChoice::Picked(info) => find_device_by_id(&info.id)?
                .with_context(|| format!("the audio device '{}' is not connected", info.name))
                .map_err(|error| {
                    error
                        .fix("connect it, or pick another audio input")
                        .attach(DeviceNotConnected)
                })?,
        };
        Self::new_from_device(&device, buffer_duration, version)
    }

    fn new_from_device(
        device: &cpal::Device,
        buffer_duration: Duration,
        version: Arc<AtomicU64>,
    ) -> Result<Self> {
        let device_id = device.id()?;
        let config = device.default_input_config()?;
        let channel_count = config.channels() as u32;
        let sample_rate_in_hertz = config.sample_rate();
        let buffer = Arc::new(Mutex::new(AudioBuffer::new(
            channel_count,
            sample_count(buffer_duration, sample_rate_in_hertz),
        )));
        let events = Arc::new(StreamEvents::default());

        let stream = Self::build_stream(
            device,
            &config,
            Arc::clone(&buffer),
            Arc::clone(&version),
            Arc::clone(&events),
        )?;

        Ok(Self {
            stream: Some(stream),
            buffer,
            version,
            events,
            device: AudioDeviceInfo {
                name: device_name(device),
                id: device_id,
            },
            sample_rate_in_hertz,
            dropouts: DropoutTally::default(),
        })
    }

    fn build_stream(
        device: &cpal::Device,
        config: &cpal::SupportedStreamConfig,
        buffer: Arc<Mutex<AudioBuffer>>,
        version: Arc<AtomicU64>,
        events: Arc<StreamEvents>,
    ) -> Result<cpal::Stream> {
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(
                config.config(),
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    store_samples(&buffer, &version, data);
                },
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

    /// Returns per-channel raw samples covering the given duration, as received from the device.
    /// Typically in [-1, 1] range.
    /// Returns a copy so the mutex is released immediately and the audio callback thread can keep writing.
    /// Automatically grows the ring buffer if needed.
    pub fn latest_samples(&self, duration: Duration) -> Vec<Vec<f32>> {
        let count = sample_count(duration, self.sample_rate_in_hertz);
        let mut buffer = lock(&self.buffer);
        buffer.grow_if_necessary(count);
        buffer.latest_samples(count)
    }

    /// The rate the device delivers its samples at.
    pub fn sample_rate_in_hertz(&self) -> u32 {
        self.sample_rate_in_hertz
    }

    /// Moves whenever new samples arrive.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }

    pub fn buffer_size(&self) -> u32 {
        lock(&self.buffer).capacity as u32
    }

    /// Ensure the ring buffer can hold at least `duration` worth of samples. Preserves existing data.
    pub fn ensure_buffer_duration(&self, duration: Duration) {
        lock(&self.buffer).grow_if_necessary(sample_count(duration, self.sample_rate_in_hertz));
    }

    /// Called once per frame: logs what the stream went through that needs
    /// no action - dropouts, counted over a few seconds; the input device
    /// switched; real-time priority refused.
    pub fn poll(&mut self) {
        self.log_events(Instant::now());
    }

    /// Diagnostics, at `info`: worth having in every log, since a report of
    /// jittery audio-reactive visuals is explained by them, and rare - a
    /// burst of dropouts is one line.
    fn log_events(&mut self, now: Instant) {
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
        let new = self.events.dropouts.swap(0, Ordering::Relaxed);
        if let Some((count, over)) = self.dropouts.record(new, now) {
            tracing::info!(
                "audio input: {count} dropouts in the last {:.0} s - samples lost while the machine was too busy to collect them",
                over.as_secs_f64()
            );
        }
    }
}

impl StreamEvents {
    /// On the audio thread: what needs no action is counted or flagged, for
    /// the frame to log; a real failure is kept for the app to show.
    fn record(&self, error: cpal::Error) {
        match error.kind() {
            cpal::ErrorKind::Xrun => {
                self.dropouts.fetch_add(1, Ordering::Relaxed);
            }
            // cpal followed the new default device itself. A kind it added,
            // removed and re-added across 0.18.x.
            cpal::ErrorKind::DeviceChanged => self.rerouted.store(true, Ordering::Relaxed),
            cpal::ErrorKind::RealtimeDenied => self.realtime_denied.store(true, Ordering::Relaxed),
            kind => {
                if kind == cpal::ErrorKind::DeviceNotAvailable {
                    self.device_lost.store(true, Ordering::Relaxed);
                }
                *lock(&self.failure) = Some(stream_failure(error));
            }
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
    /// Adds `new` dropouts. Once [`DROPOUT_WINDOW`] has passed since the
    /// first one not logged yet, returns how many came, and over how long.
    fn record(&mut self, new: u64, now: Instant) -> Option<(u64, Duration)> {
        if new > 0 {
            self.count += new;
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
fn stream_failure(error: cpal::Error) -> Error {
    let fix = match error.kind() {
        cpal::ErrorKind::PermissionDenied => {
            "allow this app to use the microphone in your system's privacy settings"
        }
        cpal::ErrorKind::DeviceBusy => "close the other app using it, or pick another device",
        cpal::ErrorKind::DeviceNotAvailable => "connect it again: it reconnects on its own",
        _ => "pick another audio input device",
    };
    Error::from(error)
        .context("the audio input stopped")
        .fix(fix)
}

/// How many samples a channel takes to cover `duration`.
fn sample_count(duration: Duration, sample_rate_in_hertz: u32) -> usize {
    (duration.as_secs_f32() * sample_rate_in_hertz as f32) as usize
}

/// `None` while it is not connected.
fn find_device_by_id(id: &cpal::DeviceId) -> Result<Option<cpal::Device>> {
    let mut devices = cpal::default_host()
        .input_devices()
        .context("could not list the audio input devices")?;
    Ok(devices.find(|device| device.id().ok().as_ref() == Some(id)))
}

fn device_name(device: &cpal::Device) -> String {
    match device.description() {
        Ok(description) => description.to_string(),
        Err(_) => "Unknown device".to_owned(),
    }
}

#[cfg(test)]
impl AudioCapture {
    /// A capture of no device, which never receives a sample: what a unit
    /// test's stand-in for opening a device gives.
    pub(crate) fn of_no_device(name: &str, version: Arc<AtomicU64>) -> Self {
        Self {
            stream: None,
            buffer: Arc::new(Mutex::new(AudioBuffer::new(1, 1))),
            version,
            events: Arc::new(StreamEvents::default()),
            device: AudioDeviceInfo {
                name: name.to_owned(),
                id: cpal::DeviceId::new(cpal::default_host().id(), name),
            },
            sample_rate_in_hertz: 48_000,
            dropouts: DropoutTally::default(),
        }
    }

    /// As the audio thread does when the device is unplugged.
    pub(crate) fn lose_device(&self) {
        self.events
            .record(cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ring that wrapped reads back oldest first, zero-padded in front
    /// when more is asked than it holds, and keeps that order when it grows.
    #[test]
    fn a_wrapped_ring_reads_back_in_order() {
        let mut buffer = AudioBuffer::new(1, 4);
        buffer.write_interleaved(&[1., 2., 3., 4., 5., 6.]);
        assert_eq!(buffer.latest_samples(3), [vec![4., 5., 6.]]);
        assert_eq!(buffer.latest_samples(6), [vec![0., 0., 3., 4., 5., 6.]]);
        buffer.grow_if_necessary(8);
        assert_eq!(buffer.latest_samples(4), [vec![3., 4., 5., 6.]]);
    }

    /// A real-time thread must never allocate: the allocator can take a lock
    /// or ask the OS for memory, and the device drops the samples meanwhile.
    #[test]
    fn the_audio_callback_allocates_nothing() {
        use benchmark::allocations_on_this_thread;
        let buffer = Mutex::new(AudioBuffer::new(2, 64));
        let version = AtomicU64::new(0);
        let samples = vec![0.5_f32; 2 * 100];
        let before = allocations_on_this_thread();
        drop(std::hint::black_box(Box::new(1)));
        assert!(
            allocations_on_this_thread() > before,
            "the counting allocator is installed, so a pass is not for nothing"
        );
        // A first call may set up what lasts, once: on macOS, it allocated once.
        store_samples(&buffer, &version, &samples);
        let before = allocations_on_this_thread();
        for _ in 0..10 {
            store_samples(&buffer, &version, &samples);
        }
        assert_eq!(allocations_on_this_thread(), before);
    }

    /// What the user can't act on is counted or flagged, never shown; what
    /// they can is a failure that says what to do.
    #[test]
    fn only_a_stream_error_the_user_can_act_on_is_a_failure() {
        let events = StreamEvents::default();
        for ignored in [
            cpal::ErrorKind::DeviceChanged,
            cpal::ErrorKind::Xrun,
            cpal::ErrorKind::Xrun,
            cpal::ErrorKind::RealtimeDenied,
        ] {
            events.record(cpal::Error::new(ignored));
        }
        assert!(lock(&events.failure).is_none());
        assert_eq!(events.dropouts.load(Ordering::Relaxed), 2);
        assert!(events.rerouted.load(Ordering::Relaxed));

        events.record(cpal::Error::new(cpal::ErrorKind::PermissionDenied));
        let denied = lock(&events.failure).clone().unwrap();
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
