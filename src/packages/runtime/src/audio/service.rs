use crate::audio::capture::{AudioCapture, AudioDeviceInfo, DeviceChoice, DeviceNotConnected};
use crate::jobs::{Job, JobHandle, JobLane, JobPriority, JobWork, Spawn};
use crate::operations::prelude::OperationKind;
use crate::prelude::*;
use derivative::Derivative;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::Duration;
use utils::lock;
use web_time::Instant;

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
    /// The longest duration leased, and the revision that says it.
    fn longest_and_revision(&self) -> (Option<Duration>, u64) {
        let longest = self.durations.iter().map(|(_, duration)| *duration).max();
        (longest, self.revision)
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
    /// dropped. Cheap and thread-safe: the device starts opening at the next poll.
    pub fn lease(&self, duration: Duration) -> AudioLease {
        let mut leases = lock(&self.leases);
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
            let mut leases = lock(&leases);
            leases.revision += 1;
            leases.durations.retain(|(id, _)| *id != self.id);
        }
    }
}

/// The one audio input the `Runtime` keeps open while any simulation needs
/// it: a simulation holds an [`AudioLease`] for as long as its function reads
/// audio, and the device closes when the last lease goes. The device is
/// opened lazily, by a [`Self::poll`] rather than when the lease is taken: a
/// lease is taken wherever a simulation is made, which may be a worker
/// thread (`216-Shared Runtime and Simulation.md`). Opening it is slow
/// (50-500 ms), so the poll hands it to the app's [`Spawn`] as a job and
/// picks up the capture at a later poll: until then the graph reads silence,
/// as it does before the first samples arrive.
#[derive(Derivative)]
#[derivative(Debug)]
pub struct AudioService {
    #[derivative(Debug = "ignore")]
    leases: Arc<Mutex<Leases>>,
    #[derivative(Debug = "ignore")]
    capture: Option<OpenCapture>,
    /// A device being opened, off the polling thread: its capture replaces
    /// the one there is, if any, once it is open.
    #[derivative(Debug = "ignore")]
    opening: Option<Opening>,
    /// Why the audio input could not be opened, until it is, and the lease
    /// revision the open was tried at: it is not tried again until the
    /// leases change - a new simulation, one fewer - or a device is picked,
    /// so a missing microphone costs one attempt, not one per frame.
    open_failure: Option<(u64, Error)>,
    /// What every capture the service opens moves whenever samples arrive:
    /// shared, so that a capture replacing another never gives a version
    /// the other gave, which a pull keyed on it would take for old samples.
    #[derivative(Debug = "ignore")]
    version: Arc<AtomicU64>,
    /// What opens a device: [`AudioCapture::open`], or a unit test's
    /// stand-in.
    #[derivative(Debug = "ignore")]
    open_device: OpenDevice,
}

type OpenDevice = fn(&DeviceChoice, Duration, Arc<AtomicU64>) -> Result<AudioCapture>;

/// How long a lost device is left before it is looked for again: looking
/// enumerates the devices.
const RECONNECT_INTERVAL: Duration = Duration::from_secs(1);

/// The open capture, and the lease revision its buffer was sized for: the
/// longest lease, hence the size, only changes with the revision, and
/// resizing locks the buffer the audio callback writes into.
struct OpenCapture {
    capture: AudioCapture,
    sized_at_revision: u64,
    /// When its device, once lost, was last looked for.
    reconnect_tried_at: Instant,
}

/// A device being opened by a job.
struct Opening {
    purpose: OpeningPurpose,
    /// The lease revision it was started at, which sized its buffer.
    revision: u64,
    opened: mpsc::Receiver<Result<AudioCapture>>,
    /// Keeps the job wanted: dropped, the job is cancelled.
    _job: JobHandle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpeningPurpose {
    /// The default device, or the one picked: why it fails is the
    /// service's failure.
    Open,
    /// The capture's device, lost: why it fails is the capture's.
    Reconnect,
}

impl Default for AudioService {
    fn default() -> Self {
        Self {
            leases: Arc::default(),
            capture: None,
            opening: None,
            open_failure: None,
            version: Arc::default(),
            open_device: AudioCapture::open,
        }
    }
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

    /// Once per frame, by the thread that owns the runtime: starts opening
    /// or closes the device as the leases say, through `spawner`, takes the
    /// capture an opening gave, lets an open capture log what it went
    /// through, and starts reopening its device if it was lost.
    pub fn poll(&mut self, spawner: &dyn Spawn) {
        let (longest, revision) = lock(&self.leases).longest_and_revision();
        let Some(duration) = longest else {
            self.capture = None;
            self.opening = None;
            self.open_failure = None;
            return;
        };
        self.take_opened();
        match &mut self.capture {
            Some(open) => {
                if open.sized_at_revision != revision {
                    open.capture.ensure_buffer_duration(duration);
                    open.sized_at_revision = revision;
                }
                open.capture.poll();
                if open.capture.is_device_lost()
                    && self.opening.is_none()
                    && open.reconnect_tried_at.elapsed() >= RECONNECT_INTERVAL
                {
                    open.reconnect_tried_at = Instant::now();
                    let lost = DeviceChoice::Picked(open.capture.device().clone());
                    self.start_opening(OpeningPurpose::Reconnect, lost, spawner);
                }
            }
            None if self.opening.is_some() => {}
            None if matches!(&self.open_failure, Some((tried_at, _)) if *tried_at == revision) => {}
            None => self.start_opening(OpeningPurpose::Open, DeviceChoice::Default, spawner),
        }
        // An inline spawner opened it already.
        self.take_opened();
    }

    /// The open capture, for the ops that read it.
    pub fn capture(&self) -> Option<&AudioCapture> {
        self.capture.as_ref().map(|open| &open.capture)
    }

    /// Slow - it enumerates the devices: never on the UI thread.
    pub fn list_devices() -> Result<Vec<AudioDeviceInfo>> {
        AudioCapture::list_input_devices()
    }

    /// `None` with no audio input open, or while it is disconnected.
    pub fn device_name(&self) -> Option<&str> {
        self.capture.as_ref()?.capture.current_device_name()
    }

    /// Starts opening `device`, through `spawner`, in place of the device
    /// open or being opened. Only has effect while some simulation needs
    /// audio; why it fails is [`Self::failure`].
    pub fn set_device(&mut self, device: &AudioDeviceInfo, spawner: &dyn Spawn) {
        if lock(&self.leases).longest_and_revision().0.is_none() {
            return;
        }
        let picked = DeviceChoice::Picked(device.clone());
        self.start_opening(OpeningPurpose::Open, picked, spawner);
        self.take_opened();
    }

    /// Why the audio input a simulation needs is not working, while it
    /// isn't: it could not be opened, or it stopped. An ongoing condition,
    /// for the app to show until it clears. `None` while it is being
    /// opened.
    pub fn failure(&self) -> Option<Error> {
        self.open_failure
            .as_ref()
            .map(|(_, error)| error.clone())
            .or_else(|| self.capture.as_ref()?.capture.failure())
    }

    /// Starts a job opening `device`, sized for the longest lease, in place
    /// of any opening under way.
    fn start_opening(
        &mut self,
        purpose: OpeningPurpose,
        device: DeviceChoice,
        spawner: &dyn Spawn,
    ) {
        let (longest, revision) = lock(&self.leases).longest_and_revision();
        let Some(duration) = longest else {
            return;
        };
        let (sender, opened) = mpsc::sync_channel(1);
        let open_device = self.open_device;
        let version = self.version.clone();
        let job = Job {
            name: "Open the audio input".to_owned(),
            // Waits on the OS and the device's driver.
            lane: JobLane::Io,
            work: JobWork::Compute(Box::new(move || {
                // Nobody wants it any more: the capture closes here.
                let _ = sender.send(open_device(&device, duration, version));
                Ok(Vec::new())
            })),
        };
        self.opening = Some(Opening {
            purpose,
            revision,
            opened,
            _job: spawner.spawn(OperationKind::AudioInput, JobPriority::Awaited, job),
        });
    }

    /// Takes what the opening under way gave, once it is done.
    fn take_opened(&mut self) {
        let Some(opening) = self.opening.take() else {
            return;
        };
        let opened = match opening.opened.try_recv() {
            Ok(opened) => opened,
            Err(mpsc::TryRecvError::Empty) => {
                self.opening = Some(opening);
                return;
            }
            // Only a spawner refusing jobs drops one unrun, which no
            // spawner does but while its app quits.
            Err(mpsc::TryRecvError::Disconnected) => Err(internal_error!(
                "the job opening the audio input was dropped before it ran"
            )),
        };
        let Opening {
            purpose, revision, ..
        } = opening;
        match (opened, purpose) {
            (Ok(capture), _) => {
                self.capture = Some(OpenCapture {
                    capture,
                    sized_at_revision: revision,
                    reconnect_tried_at: Instant::now(),
                });
                self.open_failure = None;
            }
            (Err(error), OpeningPurpose::Open) => self.open_failure = Some((revision, error)),
            // Not connected again yet: the stream's own failure stays.
            (Err(error), OpeningPurpose::Reconnect)
                if error.find::<DeviceNotConnected>().is_some() => {}
            (Err(error), OpeningPurpose::Reconnect) => {
                if let Some(open) = &self.capture {
                    open.capture
                        .set_failure(error.context("could not reconnect the audio device"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{InlineSpawn, JobCompleter};

    /// Holds each job it is given until the test runs it, as a busy
    /// scheduler would.
    #[derive(Debug, Default)]
    struct HeldSpawn {
        held: Mutex<Vec<HeldJob>>,
        spawned: Mutex<usize>,
    }

    struct HeldJob(Job, JobCompleter);

    impl std::fmt::Debug for HeldJob {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            self.0.fmt(formatter)
        }
    }

    impl Spawn for HeldSpawn {
        fn spawn(&self, _kind: OperationKind, _priority: JobPriority, job: Job) -> JobHandle {
            let (handle, completer) = JobHandle::new();
            lock(&self.held).push(HeldJob(job, completer));
            *lock(&self.spawned) += 1;
            handle
        }

        fn is_inline(&self) -> bool {
            false
        }
    }

    impl HeldSpawn {
        fn run_held(&self) {
            for HeldJob(job, completer) in std::mem::take(&mut *lock(&self.held)) {
                completer.complete(job.work.run_blocking());
            }
        }

        fn spawned(&self) -> usize {
            *lock(&self.spawned)
        }
    }

    fn service_opening_with(open_device: OpenDevice) -> AudioService {
        AudioService {
            open_device,
            ..AudioService::new()
        }
    }

    fn microphone(_: &DeviceChoice, _: Duration, version: Arc<AtomicU64>) -> Result<AudioCapture> {
        Ok(AudioCapture::of_no_device("microphone", version))
    }

    fn no_microphone(_: &DeviceChoice, _: Duration, _: Arc<AtomicU64>) -> Result<AudioCapture> {
        Err(utils::user_error!("no default audio input device"))
    }

    /// The poll only starts the opening: the capture comes at a later poll,
    /// once the job ran, and polls meanwhile start no other.
    #[test]
    fn the_device_opens_in_a_job() {
        let spawner = HeldSpawn::default();
        let mut service = service_opening_with(microphone);
        let _lease = service.leases().lease(Duration::from_secs(1));
        service.poll(&spawner);
        service.poll(&spawner);
        assert!(
            service.capture().is_none(),
            "the graph reads silence meanwhile"
        );
        assert!(service.failure().is_none(), "opening is no failure");
        assert_eq!(spawner.spawned(), 1);

        spawner.run_held();
        service.poll(&spawner);
        assert!(service.capture().is_some());
        service.poll(&spawner);
        assert_eq!(spawner.spawned(), 1);
    }

    /// What the `tests` app and the Player run on: no frame without audio.
    #[test]
    fn an_inline_spawner_opens_the_device_in_the_poll() {
        let mut service = service_opening_with(microphone);
        let _lease = service.leases().lease(Duration::from_secs(1));
        service.poll(&InlineSpawn);
        assert!(service.capture().is_some());
    }

    /// A missing microphone costs one attempt, not one per frame: it is
    /// tried again once the leases change.
    #[test]
    fn a_failed_open_is_retried_only_once_the_leases_change() {
        let spawner = HeldSpawn::default();
        let mut service = service_opening_with(no_microphone);
        let _lease = service.leases().lease(Duration::from_secs(1));
        service.poll(&spawner);
        spawner.run_held();
        for _ in 0..3 {
            service.poll(&spawner);
            assert!(service.failure().is_some());
        }
        assert_eq!(spawner.spawned(), 1);

        let _another = service.leases().lease(Duration::from_secs(2));
        service.poll(&spawner);
        assert_eq!(spawner.spawned(), 2);
    }

    /// A lost device is looked for in a job too, at most once a second,
    /// and the capture of it found again replaces the lost one.
    #[test]
    fn a_lost_device_is_reopened_in_a_job() {
        let spawner = HeldSpawn::default();
        let mut service = service_opening_with(microphone);
        let _lease = service.leases().lease(Duration::from_secs(1));
        service.poll(&InlineSpawn);
        let lost = service.capture().unwrap();
        lost.lose_device();
        assert!(lost.current_device_name().is_none());

        service.poll(&spawner);
        assert_eq!(spawner.spawned(), 0, "looked for once a second");
        let open = service.capture.as_mut().unwrap();
        open.reconnect_tried_at -= RECONNECT_INTERVAL;
        service.poll(&spawner);
        service.poll(&spawner);
        assert_eq!(spawner.spawned(), 1);

        spawner.run_held();
        service.poll(&spawner);
        assert_eq!(service.device_name(), Some("microphone"));
    }
}
