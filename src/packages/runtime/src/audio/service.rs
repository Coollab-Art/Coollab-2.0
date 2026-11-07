//! The one audio input the `Runtime` keeps open while any simulation needs
//! it: a simulation holds an [`AudioLease`] for as long as its function reads
//! audio, and the device closes when the last lease goes.

use crate::audio::{AudioCapture, AudioDeviceInfo};
use crate::prelude::*;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

/// What the leases share: how long a buffer each needs, so the capture is
/// sized for the longest.
#[derive(Default)]
struct Leases {
    durations: Vec<(u64, Duration)>,
    next_id: u64,
}

impl Leases {
    fn longest(&self) -> Option<Duration> {
        self.durations.iter().map(|(_, duration)| *duration).max()
    }
}

/// Takes leases on the audio input from any thread: what a `RuntimeHandle`
/// carries.
#[derive(Clone)]
pub struct AudioLeaser {
    leases: Arc<Mutex<Leases>>,
}

impl AudioLeaser {
    /// Registers a need for `duration` of audio, kept until the lease is
    /// dropped. Cheap and thread-safe: the device opens on the next poll.
    pub fn lease(&self, duration: Duration) -> AudioLease {
        let mut leases = utils::lock(&self.leases);
        let id = leases.next_id;
        leases.next_id += 1;
        leases.durations.push((id, duration));
        AudioLease {
            id,
            leases: Arc::downgrade(&self.leases),
        }
    }
}

impl std::fmt::Debug for AudioLeaser {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AudioLeaser")
            .finish_non_exhaustive()
    }
}

/// Keeps an [`AudioLease`]'s need registered for as long as it lives.
pub struct AudioLease {
    id: u64,
    leases: Weak<Mutex<Leases>>,
}

impl Drop for AudioLease {
    fn drop(&mut self) {
        if let Some(leases) = self.leases.upgrade() {
            utils::lock(&leases)
                .durations
                .retain(|(id, _)| *id != self.id);
        }
    }
}

impl std::fmt::Debug for AudioLease {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("AudioLease").finish_non_exhaustive()
    }
}

/// Opens the audio input when a lease needs it and closes it when none
/// does. The device is opened lazily, on the next [`Self::poll`] rather than
/// when the lease is taken: a lease is taken wherever a simulation is made,
/// which may be a worker thread, while the device is opened by whoever polls
/// (`216-Shared Runtime and Simulation.md`).
#[derive(Default)]
pub struct AudioService {
    leases: Arc<Mutex<Leases>>,
    capture: Option<AudioCapture>,
    /// Why the audio input could not be opened, until it is.
    open_failure: Option<Error>,
}

impl std::fmt::Debug for AudioService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AudioService")
            .field("is_open", &self.capture.is_some())
            .finish_non_exhaustive()
    }
}

impl AudioService {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes leases, from any thread.
    pub fn leaser(&self) -> AudioLeaser {
        AudioLeaser {
            leases: self.leases.clone(),
        }
    }

    /// Once per frame, by the thread that owns the runtime: opens or closes
    /// the device as the leases say, and lets an open capture log what it
    /// went through and reconnect if lost.
    pub fn poll(&mut self) {
        let Some(duration) = utils::lock(&self.leases).longest() else {
            self.capture = None;
            self.open_failure = None;
            return;
        };
        match &mut self.capture {
            Some(capture) => {
                capture.ensure_buffer_duration(duration);
                capture.poll();
            }
            // TODO(Audio) Opens the device on the polling thread (50-500 ms): the service should open it on a thread of its own, and own reconnecting too.
            // The graph still runs without it, on silence: not a failure of
            // the function, a status of its own (`failure`).
            None => match AudioCapture::new_default_device(duration) {
                Ok(capture) => {
                    self.capture = Some(capture);
                    self.open_failure = None;
                }
                Err(error) => self.open_failure = Some(error),
            },
        }
    }

    /// The open capture, for the ops that read it.
    pub fn capture(&self) -> Option<&AudioCapture> {
        self.capture.as_ref()
    }

    pub fn list_devices() -> Result<Vec<AudioDeviceInfo>> {
        AudioCapture::list_input_devices()
    }

    /// `None` with no audio input open, or while it is disconnected.
    pub fn device_name(&self) -> Result<Option<String>> {
        match &self.capture {
            Some(capture) => capture.current_device_name(),
            None => Ok(None),
        }
    }

    /// Only has effect while some simulation needs audio.
    pub fn set_device(&mut self, device: &AudioDeviceInfo) -> Result<()> {
        let Some(duration) = utils::lock(&self.leases).longest() else {
            return Ok(());
        };
        self.capture = Some(AudioCapture::new_from_device_info(device, duration)?);
        self.open_failure = None;
        Ok(())
    }

    /// Why the audio input a simulation needs is not working, while it
    /// isn't: it could not be opened, or it stopped. An ongoing condition,
    /// for the app to show until it clears.
    pub fn failure(&self) -> Option<Error> {
        self.open_failure
            .clone()
            .or_else(|| self.capture.as_ref()?.failure())
    }
}
