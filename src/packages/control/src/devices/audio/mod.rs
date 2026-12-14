//! The audio devices: the input a periodic task opens, opens again once it stops - unplugged,
//! taken by another app - or while it fails to open, and the snapshot of its last samples a driver
//! gives the audio role; and the playback of a file (`playback/`). See
//! `364-Audio Role and Devices.md` and `56-ISF Audio.md`.

mod capture;
mod playback;
mod ring;
mod stream;

use capture::AudioCapture;
use derivative::Derivative;
pub use playback::{AudioEnding, AudioFile, AudioPlayback, STAND_IN_OUTPUT_RATE_IN_HERTZ};
pub(crate) use ring::Ring;
use serde::{Deserialize, Serialize};
use slots::{AUDIO_CHANNELS, SILENT_SAMPLE_RATE_IN_HERTZ, laid_on_audio_channels};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskHandle, TaskKey, Tasks,
    UserCancel, Visibility, WhenUnwanted,
};
use utils::{Error, Result, lock, user_error};

/// Which input device "live" audio means on this machine.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum AudioInputChoice {
    /// The system's default input, whichever it is now.
    #[default]
    Default,
    /// That device, found by its id, else by its name.
    Device(AudioInputDevice),
}

/// An input device, as a user picks it and as the choice is saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AudioInputDevice {
    /// cpal's `DeviceId` in its string form (`<host>:<device>`), which tells apart two devices of
    /// one name. `None` when the system gives none, or for a choice saved before ids were.
    pub id: Option<String>,
    /// What the user sees, and what finds the device when none has its id.
    pub name: String,
}

impl AudioInputDevice {
    /// What `devices` pairs with this one: the device of its id, else the first of its name.
    fn find_among<T>(&self, devices: impl IntoIterator<Item = (AudioInputDevice, T)>) -> Result<T> {
        let mut of_its_name = None;
        for (device, found) in devices {
            if self.id.is_some() && device.id == self.id {
                return Ok(found);
            }
            if of_its_name.is_none() && device.name == self.name {
                of_its_name = Some(found);
            }
        }
        of_its_name.ok_or_else(|| {
            user_error!("the audio input '{}' is not connected", self.name)
                .fix("connect it, or pick another audio input")
        })
    }
}

/// The last samples of the audio input, laid on the audio role's channels
/// (`slots::AUDIO_CHANNELS`): a mono device feeds both, a device of more channels its first ones.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioSnapshot {
    pub channels: [Vec<f32>; AUDIO_CHANNELS.len()],
    pub sample_rate_in_hertz: f64,
}

impl AudioSnapshot {
    /// What no device hears: no sample at all.
    pub fn silence() -> Self {
        Self {
            channels: Default::default(),
            sample_rate_in_hertz: f64::from(SILENT_SAMPLE_RATE_IN_HERTZ),
        }
    }

    /// `channels` of a device at `sample_rate_in_hertz`, laid on the role's channels.
    fn laid_out(channels: Vec<Vec<f32>>, sample_rate_in_hertz: u32) -> Self {
        Self {
            channels: laid_on_audio_channels(channels),
            sample_rate_in_hertz: f64::from(sample_rate_in_hertz),
        }
    }
}

/// An open device, capturing or playing until dropped.
trait DeviceStream: Send + 'static {
    fn device_name(&self) -> &str;
    /// What stops it now, if anything: its device unplugged, another app taking it.
    fn problem(&self) -> Option<Error>;
    /// Logs what its stream went through that needs no action.
    fn log_events(&mut self);
}

/// An open input device, captured until dropped.
trait Capture: DeviceStream {
    fn ring(&self) -> Ring;
}

/// Where the input devices come from: the system's, or a stand-in.
trait Inputs: Send + Sync + 'static {
    /// The input devices plugged in.
    fn listed(&self) -> Result<Vec<AudioInputDevice>>;

    /// The device `choice` names, opened with its ring holding `history`.
    fn open(&self, choice: &AudioInputChoice, history: Duration) -> Result<Box<dyn Capture>>;

    /// Feeds interleaved stereo `samples` to a stand-in device: nothing on a real one.
    fn push_samples(&self, samples: &[f32]);
}

/// Called when what a device tells changes, so an app idle between frames runs one to show it.
type Wake = Arc<dyn Fn() + Send + Sync>;

/// Changes `status` with `change`, waking the app when what a user `seen`s of it changed.
fn publish_seen<S, T: PartialEq>(
    status: &Mutex<S>,
    seen: impl Fn(&S) -> T,
    wake: &Wake,
    change: impl FnOnce(&mut S),
) {
    let mut status = lock(status);
    let before = seen(&status);
    change(&mut status);
    if seen(&status) != before {
        wake();
    }
}

/// What the task watching the input publishes, as of its last round.
#[derive(Default)]
struct InputStatus {
    /// The ring of the device open, if any.
    ring: Option<Ring>,
    device_name: Option<String>,
    /// The input devices plugged in, listed while [`Watch::listing`].
    devices: Vec<AudioInputDevice>,
    problem: Option<Error>,
}

impl InputStatus {
    /// What a user sees of it: whether it changed is whether to wake the app.
    fn seen(&self) -> (Option<String>, Vec<AudioInputDevice>, Option<String>) {
        (
            self.device_name.clone(),
            self.devices.clone(),
            self.problem.as_ref().map(Error::to_string),
        )
    }
}

/// What one watching task shares with the input: a fresh one for each task, so a task cancelled
/// in the middle of a round writes into one nobody reads anymore.
struct Watch {
    status: Mutex<InputStatus>,
    /// How much of the input its readers read: what a device is opened to hold.
    history: Mutex<Duration>,
    /// Whether the devices plugged in are listed each round: only while someone looks at them.
    listing: AtomicBool,
    wake: Wake,
}

impl Watch {
    fn new(history: Duration, listing: bool, wake: Wake) -> Self {
        Self {
            status: Mutex::default(),
            history: Mutex::new(history),
            listing: AtomicBool::new(listing),
            wake,
        }
    }
}

/// How often the input devices are listed again, and a stopped or failed device - an input or an
/// output - opened again.
const DEVICE_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// The machine's audio input: opened only while something reads it ([`Self::keep_open`]), by a
/// task replaced when the device wanted changes.
pub(super) struct AudioInput {
    inputs: Arc<dyn Inputs>,
    wanted: AudioInputChoice,
    history: Duration,
    listing: bool,
    wake: Wake,
    /// Shared with the task watching the device, while something reads it.
    watch: Arc<Watch>,
    task: Option<TaskHandle<()>>,
}

impl AudioInput {
    /// The system's input devices, through cpal, calling `wake` when what it tells changes.
    pub(super) fn system(wake: Wake) -> Self {
        Self::of_inputs(Arc::new(SystemInputs), wake)
    }

    /// One device, "Test input", stereo at `SILENT_SAMPLE_RATE_IN_HERTZ`, hearing what
    /// [`Self::push_samples`] gives it: what tests hear instead of the machine's microphone.
    pub(super) fn stand_in(wake: Wake) -> Self {
        let ring = Ring::new(2, SILENT_SAMPLE_RATE_IN_HERTZ, Duration::ZERO);
        Self::of_inputs(Arc::new(StandInInputs { ring }), wake)
    }

    fn of_inputs(inputs: Arc<dyn Inputs>, wake: Wake) -> Self {
        Self {
            inputs,
            wanted: AudioInputChoice::Default,
            history: Duration::ZERO,
            listing: false,
            watch: Arc::new(Watch::new(Duration::ZERO, false, wake.clone())),
            wake,
            task: None,
        }
    }

    /// Makes `wanted` the device to open: reopened at once while kept open.
    pub(super) fn set_wanted(&mut self, tasks: &Tasks, wanted: &AudioInputChoice) {
        if *wanted == self.wanted {
            return;
        }
        self.wanted = wanted.clone();
        if self.task.is_some() {
            self.start_watching(tasks);
        }
    }

    /// Keeps the device open holding `history` of it, or closes it on `None`: nothing reads the
    /// audio, so no microphone is held and no permission is asked.
    pub(super) fn keep_open(&mut self, tasks: &Tasks, history: Option<Duration>) {
        let Some(history) = history else {
            self.task = None;
            self.watch = Arc::new(Watch::new(self.history, self.listing, self.wake.clone()));
            return;
        };
        self.history = history;
        *lock(&self.watch.history) = history;
        let ring = lock(&self.watch.status).ring.clone();
        if let Some(ring) = ring {
            ring.grow_to(history);
        }
        if self.task.is_none() {
            self.start_watching(tasks);
        }
    }

    /// Lists the devices plugged in while `listing`, for [`Self::devices`].
    pub(super) fn set_device_listing(&mut self, listing: bool) {
        self.listing = listing;
        self.watch.listing.store(listing, Ordering::Relaxed);
    }

    fn start_watching(&mut self, tasks: &Tasks) {
        // The old task's capture is dropped with it, closing its device.
        self.task = None;
        self.watch = Arc::new(Watch::new(self.history, self.listing, self.wake.clone()));
        let spawned = tasks.spawn(WatchAudioInput {
            inputs: self.inputs.clone(),
            watch: self.watch.clone(),
            wanted: self.wanted.clone(),
        });
        match spawned {
            Ok(task) => self.task = Some(task),
            Err(error) => {
                lock(&self.watch.status).problem =
                    Some(error.context("could not start watching the audio input"));
            }
        }
    }

    /// The last `history` of the device open, laid on the audio role's channels: silence while
    /// none is.
    pub(super) fn snapshot(&self, history: Duration) -> AudioSnapshot {
        let ring = lock(&self.watch.status).ring.clone();
        match ring {
            Some(ring) => AudioSnapshot::laid_out(
                ring.latest(history, AUDIO_CHANNELS.len()),
                ring.sample_rate_in_hertz(),
            ),
            None => AudioSnapshot::silence(),
        }
    }

    pub(super) fn device_name(&self) -> Option<String> {
        lock(&self.watch.status).device_name.clone()
    }

    /// The input devices plugged in, as of the last listing: listed only while the input is kept
    /// open and [`Self::set_device_listing`] asks for them.
    pub(super) fn devices(&self) -> Vec<AudioInputDevice> {
        lock(&self.watch.status).devices.clone()
    }

    pub(super) fn problem(&self) -> Option<Error> {
        lock(&self.watch.status).problem.clone()
    }

    /// Feeds the stand-in device interleaved stereo `samples`: nothing on the system's devices.
    pub(super) fn push_samples(&self, samples: &[f32]) {
        self.inputs.push_samples(samples);
    }
}

/// Opens the device wanted, then each [`DEVICE_CHECK_INTERVAL`] lists the devices, and opens it
/// again once it stops or while it fails to open. Its future owns the capture: cancelled, it
/// closes the device.
#[derive(Derivative)]
#[derivative(Debug)]
struct WatchAudioInput {
    #[derivative(Debug = "ignore")]
    inputs: Arc<dyn Inputs>,
    #[derivative(Debug = "ignore")]
    watch: Arc<Watch>,
    wanted: AudioInputChoice,
}

impl Task for WatchAudioInput {
    type Output = ();

    fn name(&self) -> String {
        "Watch the audio input".into()
    }

    fn family(&self) -> Family {
        Family::Background
    }

    /// The body only awaits its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// Wanted by the devices holding its handle.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    /// Keeps running during a performance: a scene may hear the input.
    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why:
                "It opens the audio input the graph hears: cancelled, the graph would hear silence"
                    .into(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let mut capture: Option<Box<dyn Capture>> = None;
        loop {
            let stopped = self.forget_stopped(&mut capture);
            let (listed, opened) = self.list_and_open(&task, capture.is_none()).await?;
            self.publish(listed, opened, &mut capture, stopped);
            task.sleep(DEVICE_CHECK_INTERVAL).await;
        }
    }
}

impl WatchAudioInput {
    /// Drops `capture` once it stopped capturing, so this round opens the device again: what
    /// stopped it.
    fn forget_stopped(&self, capture: &mut Option<Box<dyn Capture>>) -> Option<Error> {
        let problem = capture.as_ref()?.problem()?;
        *capture = None;
        let mut status = lock(&self.watch.status);
        *status = InputStatus {
            devices: std::mem::take(&mut status.devices),
            ..InputStatus::default()
        };
        Some(problem)
    }

    /// Off the task's thread, since both block: the devices listed, if they are wanted, and the
    /// device wanted opened, if `opens`.
    async fn list_and_open(
        &self,
        task: &TaskContext,
        opens: bool,
    ) -> Result<(
        Option<Result<Vec<AudioInputDevice>>>,
        Option<Result<Box<dyn Capture>>>,
    )> {
        let inputs = self.inputs.clone();
        let wanted = self.wanted.clone();
        let history = *lock(&self.watch.history);
        let lists = self.watch.listing.load(Ordering::Relaxed);
        task.blocking(move || {
            let listed = lists.then(|| inputs.listed());
            let opened = opens.then(|| inputs.open(&wanted, history));
            (listed, opened)
        })
        .await
    }

    /// Tells what this round found: the devices listed, the device opened - kept in `capture` -,
    /// and the problem if any, `stopped` the one of a capture this round dropped. Wakes the app
    /// when what a user sees of it changed.
    fn publish(
        &self,
        listed: Option<Result<Vec<AudioInputDevice>>>,
        opened: Option<Result<Box<dyn Capture>>>,
        capture: &mut Option<Box<dyn Capture>>,
        stopped: Option<Error>,
    ) {
        publish_seen(
            &self.watch.status,
            InputStatus::seen,
            &self.watch.wake,
            |status| {
                let mut problem = None;
                match listed {
                    Some(Ok(devices)) => status.devices = devices,
                    Some(Err(error)) => problem = Some(error),
                    None => {}
                }
                match opened {
                    Some(Ok(opened)) => {
                        status.ring = Some(opened.ring());
                        status.device_name = Some(opened.device_name().to_owned());
                        *capture = Some(opened);
                    }
                    Some(Err(error)) => problem = Some(error),
                    None => {}
                }
                if let Some(capture) = capture {
                    capture.log_events();
                    problem = capture.problem().or(problem);
                }
                // Until a round sees the device reopened capture.
                status.problem = problem.or(stopped);
            },
        );
    }
}

/// The system's input devices, through cpal.
struct SystemInputs;

impl Inputs for SystemInputs {
    fn listed(&self) -> Result<Vec<AudioInputDevice>> {
        capture::input_devices()
    }

    fn open(&self, choice: &AudioInputChoice, history: Duration) -> Result<Box<dyn Capture>> {
        Ok(Box::new(AudioCapture::open(choice, history)?))
    }

    fn push_samples(&self, _samples: &[f32]) {}
}

/// The name of [`AudioInput::stand_in`]'s one device.
const STAND_IN_DEVICE: &str = "Test input";

/// [`AudioInput::stand_in`]'s one device.
fn stand_in_device() -> AudioInputDevice {
    AudioInputDevice {
        id: Some("stand-in:test-input".to_owned()),
        name: STAND_IN_DEVICE.to_owned(),
    }
}

/// One device, which hears what a test pushes into its ring.
struct StandInInputs {
    ring: Ring,
}

struct StandInCapture {
    ring: Ring,
}

impl Inputs for StandInInputs {
    fn listed(&self) -> Result<Vec<AudioInputDevice>> {
        Ok(vec![stand_in_device()])
    }

    fn open(&self, choice: &AudioInputChoice, history: Duration) -> Result<Box<dyn Capture>> {
        if let AudioInputChoice::Device(wanted) = choice {
            wanted.find_among([(stand_in_device(), ())])?;
        }
        self.ring.grow_to(history);
        Ok(Box::new(StandInCapture {
            ring: self.ring.clone(),
        }))
    }

    fn push_samples(&self, samples: &[f32]) {
        self.ring.write_interleaved(samples);
    }
}

impl Capture for StandInCapture {
    fn ring(&self) -> Ring {
        self.ring.clone()
    }
}

impl DeviceStream for StandInCapture {
    fn device_name(&self) -> &str {
        STAND_IN_DEVICE
    }

    fn problem(&self) -> Option<Error> {
        None
    }

    fn log_events(&mut self) {}
}

#[cfg(test)]
mod tests;
