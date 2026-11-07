use crate::audio::{AudioCapture, AudioDeviceInfo};
use crate::prelude::*;
use derivative::Derivative;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

/// What the leases share: how long a buffer each needs, so the capture is
/// sized for the longest.
#[derive(Default)]
struct Leases {
    durations: Vec<(u64, Duration)>,
    next_id: u64,
    /// Moves each time a lease is taken or dropped: what tells the service a
    /// failed open is worth another try.
    revision: u64,
}

impl Leases {
    fn longest(&self) -> Option<Duration> {
        self.durations.iter().map(|(_, duration)| *duration).max()
    }
}

/// Grants leases on the audio input, from any thread: what a `RuntimeHandle`
/// carries.
#[derive(Clone, Derivative)]
#[derivative(Debug)]
pub struct AudioLeases {
    #[derivative(Debug = "ignore")]
    leases: Arc<Mutex<Leases>>,
}

impl AudioLeases {
    /// Registers a need for `duration` of audio, kept until the lease is
    /// dropped. Cheap and thread-safe: the device opens on the next poll.
    pub fn lease(&self, duration: Duration) -> AudioLease {
        let mut leases = utils::lock(&self.leases);
        let id = leases.next_id;
        leases.next_id += 1;
        leases.revision += 1;
        leases.durations.push((id, duration));
        AudioLease {
            id,
            leases: Arc::downgrade(&self.leases),
        }
    }
}

/// A need for the audio input, registered for as long as this lives;
/// dropping it releases the need.
#[derive(Derivative)]
#[derivative(Debug)]
pub struct AudioLease {
    id: u64,
    #[derivative(Debug = "ignore")]
    leases: Weak<Mutex<Leases>>,
}

impl Drop for AudioLease {
    fn drop(&mut self) {
        if let Some(leases) = self.leases.upgrade() {
            let mut leases = utils::lock(&leases);
            leases.revision += 1;
            leases.durations.retain(|(id, _)| *id != self.id);
        }
    }
}

/// The one audio input the `Runtime` keeps open while any simulation needs
/// it: a simulation holds an [`AudioLease`] for as long as its function reads
/// audio, and the device closes when the last lease goes. The device is
/// opened lazily, on the next [`Self::poll`] rather than when the lease is
/// taken: a lease is taken wherever a simulation is made, which may be a
/// worker thread, while the device is opened by whoever polls
/// (`216-Shared Runtime and Simulation.md`).
#[derive(Default, Derivative)]
#[derivative(Debug)]
pub struct AudioService {
    #[derivative(Debug = "ignore")]
    leases: Arc<Mutex<Leases>>,
    #[derivative(Debug = "ignore")]
    capture: Option<AudioCapture>,
    /// Why the audio input could not be opened, until it is.
    open_failure: Option<Error>,
    /// The lease revision a failed open was tried at: it is not tried again
    /// until the leases change - a new simulation, one fewer - or a device is
    /// picked, so a missing microphone costs one attempt, not one per frame.
    failed_at_revision: Option<u64>,
}

impl AudioService {
    pub fn new() -> Self {
        Self::default()
    }

    /// Grants leases, from any thread.
    pub fn leases(&self) -> AudioLeases {
        AudioLeases {
            leases: self.leases.clone(),
        }
    }

    /// Once per frame, by the thread that owns the runtime: opens or closes
    /// the device as the leases say, and lets an open capture log what it
    /// went through and reconnect if lost.
    pub fn poll(&mut self) {
        let (longest, revision) = {
            let leases = utils::lock(&self.leases);
            (leases.longest(), leases.revision)
        };
        let Some(duration) = longest else {
            self.capture = None;
            self.open_failure = None;
            self.failed_at_revision = None;
            return;
        };
        match &mut self.capture {
            Some(capture) => {
                capture.ensure_buffer_duration(duration);
                capture.poll();
            }
            None if self.failed_at_revision == Some(revision) => {}
            // TODO(Audio) Opens the device on the polling thread (50-500 ms): the service should open it on a thread of its own, and own reconnecting too.
            // The graph still runs without it, on silence: not a failure of
            // the function, a status of its own (`failure`).
            None => match AudioCapture::new_default_device(duration) {
                Ok(capture) => {
                    self.capture = Some(capture);
                    self.open_failure = None;
                    self.failed_at_revision = None;
                }
                Err(error) => {
                    self.open_failure = Some(error);
                    self.failed_at_revision = Some(revision);
                }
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
        self.failed_at_revision = None;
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
