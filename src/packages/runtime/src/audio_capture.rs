use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use utils::Result;

/// Captures audio from an input device.
/// The capture runs on a separate high-priority thread managed by cpal.
/// Audio data is stored in a ring buffer and can be read from the main thread.
/// See `56-ISF Audio.md`.
pub struct AudioCapture {
    /// None when the device is lost; rebuilt on reconnect.
    stream: Option<cpal::Stream>,
    buffer: Arc<Mutex<AudioBuffer>>,
    version: Arc<AtomicU64>,
    device_lost: Arc<AtomicBool>,
    current_device_id: cpal::DeviceId,
    last_device_check: Instant,
    sample_rate_in_hertz: u32,
}

#[derive(Debug)]
struct AudioBuffer {
    /// Per-channel ring buffer of raw samples (typically in [-1, 1] range).
    channels: Vec<Vec<f32>>,
    /// Write position in the ring buffer.
    write_pos: usize,
    /// Total number of samples written (for knowing how much of the ring buffer is valid).
    total_written: usize,
    /// Capacity of each channel's ring buffer.
    capacity: usize,
}

impl AudioBuffer {
    fn new(channel_count: u32, capacity: u32) -> Self {
        Self {
            channels: (0..channel_count)
                .map(|_| vec![0.0; capacity as usize])
                .collect(),
            write_pos: 0,
            total_written: 0,
            capacity: capacity as usize,
        }
    }

    fn write_interleaved(&mut self, data: &[f32]) {
        let channel_count = self.channels.len();
        for (i, &sample) in data.iter().enumerate() {
            let channel = i % channel_count;
            self.channels[channel][self.write_pos] = sample;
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
        let available = self.total_written;
        for channel in &mut self.channels {
            let mut new_buf = vec![0.0; new_capacity];
            // Copy existing samples into the beginning of the new buffer, in order
            let to_copy = available.min(self.capacity);
            let start = (self.write_pos + self.capacity - to_copy) % self.capacity;
            #[allow(clippy::needless_range_loop)]
            // Index-based loop is clearer here: both `i` and `src_idx` (which uses `i + start` mod capacity) come from the same counter.
            for i in 0..to_copy {
                let src_idx = (start + i) % self.capacity;
                new_buf[i] = channel[src_idx];
            }
            *channel = new_buf;
        }
        self.write_pos = available.min(self.capacity);
        self.capacity = new_capacity;
    }

    /// Returns the latest `count` samples per channel, oldest first.
    /// If fewer samples have been written than requested, the beginning is zero-padded.
    /// Returns a copy (not an iterator) so the mutex is released immediately
    /// and the audio callback thread can keep writing.
    fn latest_samples(&self, count: usize) -> Vec<Vec<f32>> {
        let available = self.total_written;

        self.channels
            .iter()
            .map(|channel| {
                let mut result = vec![0.0; count];
                let to_read = count.min(available);
                let start = if available >= to_read {
                    (self.write_pos + self.capacity - to_read) % self.capacity
                } else {
                    0
                };
                let dest_offset = count - to_read;
                for i in 0..to_read {
                    let idx = (start + i) % self.capacity;
                    result[dest_offset + i] = channel[idx];
                }
                result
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

/// Information about an available audio input device.
#[derive(Clone, Debug)]
pub struct AudioDeviceInfo {
    pub name: String,
    id: cpal::DeviceId,
}

impl AudioCapture {
    pub fn list_input_devices() -> Vec<AudioDeviceInfo> {
        let host = cpal::default_host();
        let Some(devices) = host.input_devices().ok() else {
            // TODO(Audio) return these errors if any
            return vec![];
        };
        devices
            .filter_map(|device| {
                Some(AudioDeviceInfo {
                    name: device_name(&device),
                    id: device.id().ok()?,
                })
            })
            .collect()
    }

    /// Get the name of the currently active device, or None if no device is active.
    pub fn current_device_name(&self) -> Option<String> {
        let device = find_device_by_id(&self.current_device_id)?;
        Some(device_name(&device))
    }

    /// Create an AudioCapture that captures from the system's default input device.
    /// `buffer_duration` determines the number of samples to keep per channel in the ring buffer.
    pub fn new_default_device(buffer_duration: Duration) -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or("No default audio input device found")?;
        Self::new_from_device(&device, buffer_duration)
    }

    /// Create an AudioCapture that captures from a specific device.
    /// `buffer_duration` determines the number of samples to keep per channel in the ring buffer.
    pub fn new_from_device_info(info: &AudioDeviceInfo, buffer_duration: Duration) -> Result<Self> {
        let device = find_device_by_id(&info.id)
            .ok_or_else(|| format!("Audio device '{}' not found", info.name))?;
        Self::new_from_device(&device, buffer_duration)
    }

    fn new_from_device(device: &cpal::Device, buffer_duration: Duration) -> Result<Self> {
        let device_id = device.id()?;
        let config = device.default_input_config()?;
        let channel_count = config.channels() as u32;
        let sample_rate_in_hertz = config.sample_rate();
        let buffer_size = (buffer_duration.as_secs_f32() * sample_rate_in_hertz as f32) as u32;

        let buffer = Arc::new(Mutex::new(AudioBuffer::new(channel_count, buffer_size)));
        let version = Arc::new(AtomicU64::new(0));
        let device_lost = Arc::new(AtomicBool::new(false));

        let stream = Self::build_stream(
            device,
            &config,
            Arc::clone(&buffer),
            Arc::clone(&version),
            Arc::clone(&device_lost),
        )?;

        Ok(Self {
            stream: Some(stream),
            buffer,
            version,
            device_lost,
            current_device_id: device_id,
            last_device_check: Instant::now(),
            sample_rate_in_hertz,
        })
    }

    fn build_stream(
        device: &cpal::Device,
        config: &cpal::SupportedStreamConfig,
        buffer: Arc<Mutex<AudioBuffer>>,
        version: Arc<AtomicU64>,
        device_lost: Arc<AtomicBool>,
    ) -> Result<cpal::Stream> {
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(
                &config.config(),
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    if let Ok(mut buf) = buffer.lock() {
                        buf.write_interleaved(data);
                    }
                    version.fetch_add(1, Ordering::Relaxed);
                },
                move |err| {
                    if matches!(err, cpal::StreamError::DeviceNotAvailable) {
                        device_lost.store(true, Ordering::Relaxed);
                    }
                    // TODO(Audio) report error
                },
                None,
            )?,
            format => {
                return Err(format!(
                    "Unsupported audio sample format: {:?}. Expected F32.",
                    format
                )
                .into());
            }
        };

        stream.play()?;
        Ok(stream)
    }

    /// Returns per-channel raw samples covering the given duration.
    /// Typically in [-1, 1] range.
    /// Returns a copy so the mutex is released immediately and the audio callback thread can keep writing.
    /// Automatically grows the ring buffer if needed.
    pub fn latest_samples(&self, duration: Duration) -> Vec<Vec<f32>> {
        let count = (duration.as_secs_f32() * self.sample_rate_in_hertz as f32) as u32;
        self.latest_n_samples(count)
    }

    /// Returns the latest `count` per-channel raw samples as received from the device.
    /// Typically in [-1, 1] range.
    /// Returns a copy so the mutex is released immediately and the audio callback thread can keep writing.
    /// Automatically grows the ring buffer if needed.
    fn latest_n_samples(&self, count: u32) -> Vec<Vec<f32>> {
        let mut buf = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        buf.grow_if_necessary(count as usize);
        buf.latest_samples(count as usize)
    }

    /// Version counter, incremented each time new audio data arrives.
    /// TODO(Audio) Wire up consumers (cache invalidation / change detection).
    #[allow(dead_code)]
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }

    pub fn buffer_size(&self) -> u32 {
        self.buffer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .capacity as u32
    }

    /// Ensure the ring buffer can hold at least `duration` worth of samples. Preserves existing data.
    pub fn ensure_buffer_duration(&self, duration: Duration) {
        let needed = (duration.as_secs_f32() * self.sample_rate_in_hertz as f32) as usize;
        let mut buf = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        buf.grow_if_necessary(needed);
    }

    /// If the device was lost (disconnected), try to reconnect to the same device.
    /// Called once per frame; only does work when the device_lost flag is set.
    pub fn maybe_reconnect(&mut self) {
        if !self.device_lost.load(Ordering::Relaxed) {
            return;
        }

        // Throttle reconnection attempts
        if self.last_device_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_device_check = Instant::now();

        // Try to find the same device by ID and reconnect to it
        let host = cpal::default_host();
        let Some(devices) = host.input_devices().ok() else {
            return;
        };

        for device in devices {
            if device.id().ok().as_ref() == Some(&self.current_device_id) {
                self.stream = None;
                let Ok(config) = device.default_input_config() else {
                    return;
                };
                let channel_count = config.channels() as u32;
                self.sample_rate_in_hertz = config.sample_rate();
                *self.buffer.lock().unwrap_or_else(|e| e.into_inner()) =
                    AudioBuffer::new(channel_count, self.buffer_size());

                if let Ok(stream) = Self::build_stream(
                    &device,
                    &config,
                    Arc::clone(&self.buffer),
                    Arc::clone(&self.version),
                    Arc::clone(&self.device_lost),
                ) {
                    self.stream = Some(stream);
                    self.device_lost.store(false, Ordering::Relaxed);
                }
                // TODO(Audio) report Err
                return;
            }
        }
        // Device not found yet, will retry next check
    }
}

fn find_device_by_id(id: &cpal::DeviceId) -> Option<cpal::Device> {
    let host = cpal::default_host();
    host.input_devices()
        .ok()?
        .find(|device| device.id().ok().as_ref() == Some(id))
}

fn device_name(device: &cpal::Device) -> String {
    // On Windows, cpal's `description().name()` returns generic names like "Microphone".
    // The actual product name (e.g. "G433 Gaming Headset") is in the `extended` field,
    // which comes from Windows' DEVPKEY_Device_FriendlyName (e.g. "Microphone (G433 Gaming Headset)").
    // We prefer that when available.
    // This works on all platforms: macOS and Linux already return good names in `name()`.
    let Some(description) = device.description().ok() else {
        return "Unknown device".to_owned();
    };
    if let Some(friendly) = description.extended().first() {
        return friendly.clone();
    }
    description.to_string()
}
