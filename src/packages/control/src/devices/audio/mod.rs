//! The audio input: the device a periodic task opens, reopens once lost and retries once failed,
//! and the snapshot of its last samples a driver gives the audio role. See `56-ISF Audio.md`.

mod capture;
mod ring;

use capture::AudioCapture;
use derivative::Derivative;
pub(crate) use ring::Ring;
use serde::{Deserialize, Serialize};
use slots::AUDIO_CHANNELS;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskHandle, TaskKey, Tasks,
    UserCancel, Visibility, WhenUnwanted,
};
use utils::{Error, Result, lock};

/// Which input device "live" audio means on this machine.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum AudioInputChoice {
    /// The system's default input, whichever it is now.
    #[default]
    Default,
    /// The input of that name.
    Named(String),
}

/// The last samples of the audio input, laid on the audio role's channels
/// (`slots::AUDIO_CHANNELS`): a mono device feeds both, a device of more channels its first ones.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioSnapshot {
    pub channels: [Vec<f32>; AUDIO_CHANNELS.len()],
    pub sample_rate_in_hertz: f64,
}

impl AudioSnapshot {
    /// What no device hears: no sample at all, at the rate devices commonly run at.
    pub fn silence() -> Self {
        Self {
            channels: Default::default(),
            sample_rate_in_hertz: 48_000.0,
        }
    }

    /// `channels` of a device at `sample_rate_in_hertz`, laid on the role's channels.
    fn laid_out(mut channels: Vec<Vec<f32>>, sample_rate_in_hertz: u32) -> Self {
        channels.truncate(AUDIO_CHANNELS.len());
        let channels = match <[Vec<f32>; 2]>::try_from(channels) {
            Ok(channels) => channels,
            Err(mut fewer) => {
                let mono = fewer.pop().unwrap_or_default();
                [mono.clone(), mono]
            }
        };
        Self {
            channels,
            sample_rate_in_hertz: f64::from(sample_rate_in_hertz),
        }
    }
}

/// An open input device, captured until dropped.
trait Capture: Send + 'static {
    fn ring(&self) -> Ring;
    fn device_name(&self) -> &str;
    /// Why it captures nothing right now, while it doesn't.
    fn failure(&self) -> Option<Error>;
    /// Whether its device was unplugged: it captures nothing until opened again.
    fn is_device_lost(&self) -> bool;
    /// Logs what its stream went through that needs no action.
    fn log_events(&mut self);
}

/// Where the input devices come from: the system's, or a stand-in.
trait Inputs: Send + Sync + 'static {
    type Capture: Capture;

    /// The names of the input devices plugged in.
    fn listed(&self) -> Result<Vec<String>>;

    /// The device `choice` names, opened with its ring holding `history`.
    fn open(&self, choice: &AudioInputChoice, history: Duration) -> Result<Self::Capture>;
}

/// What the task watching the input tells the others, as of its last round.
#[derive(Default)]
struct Watched {
    /// The ring of the device open, if any.
    ring: Mutex<Option<Ring>>,
    device_name: Mutex<Option<String>>,
    devices: Mutex<Vec<String>>,
    problem: Mutex<Option<Error>>,
    /// How much of the input its readers read: what a device is opened to hold.
    history: Mutex<Duration>,
}

/// How often the devices are listed again, and a lost or failed device opened again.
const DEVICE_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// The machine's audio input: opened only while something reads it ([`Self::require`]), by a
/// task replaced when the device wanted changes.
pub(super) struct AudioInput {
    watched: Arc<Watched>,
    wanted: AudioInputChoice,
    /// Watches the device while something reads it.
    task: Option<TaskHandle<()>>,
    spawn: Box<dyn Fn(&Tasks, Arc<Watched>, AudioInputChoice) -> Result<TaskHandle<()>> + Send>,
    /// What a test feeds the stand-in device of [`Self::stand_in`], if it is one.
    pushed: Option<Ring>,
}

impl AudioInput {
    /// The system's input devices, through cpal.
    pub(super) fn system() -> Self {
        Self::of_inputs(Arc::new(SystemInputs), None)
    }

    /// One device, "Test input", stereo at 48 kHz, hearing what [`Self::push_samples`] gives it:
    /// what tests hear instead of the machine's microphone.
    pub(super) fn stand_in() -> Self {
        let ring = Ring::new(2, 48_000, Duration::ZERO);
        Self::of_inputs(Arc::new(PushedInputs { ring: ring.clone() }), Some(ring))
    }

    fn of_inputs<I: Inputs>(inputs: Arc<I>, pushed: Option<Ring>) -> Self {
        Self {
            watched: Arc::default(),
            wanted: AudioInputChoice::Default,
            task: None,
            spawn: Box::new(move |tasks, watched, wanted| {
                tasks.spawn(WatchAudioInput {
                    inputs: inputs.clone(),
                    watched,
                    wanted,
                })
            }),
            pushed,
        }
    }

    /// Opens `wanted` instead of the device open now, if it differs.
    pub(super) fn set_wanted(&mut self, tasks: &Tasks, wanted: &AudioInputChoice) {
        if *wanted == self.wanted {
            return;
        }
        self.wanted = wanted.clone();
        if self.task.is_some() {
            self.restart(tasks);
        }
    }

    /// Keeps the device open holding `history` of it, or closes it on `None`: nothing reads the
    /// audio, so no microphone is held and no permission is asked.
    pub(super) fn require(&mut self, tasks: &Tasks, history: Option<Duration>) {
        let Some(history) = history else {
            self.task = None;
            self.clear_watched();
            return;
        };
        *lock(&self.watched.history) = history;
        if let Some(ring) = &*lock(&self.watched.ring) {
            ring.grow_to(history);
        }
        if self.task.is_none() {
            self.restart(tasks);
        }
    }

    fn restart(&mut self, tasks: &Tasks) {
        // The old task's capture is dropped with it, closing its device.
        self.task = None;
        self.clear_watched();
        match (self.spawn)(tasks, self.watched.clone(), self.wanted.clone()) {
            Ok(task) => self.task = Some(task),
            Err(error) => {
                *lock(&self.watched.problem) =
                    Some(error.context("could not start watching the audio input"));
            }
        }
    }

    fn clear_watched(&self) {
        *lock(&self.watched.ring) = None;
        *lock(&self.watched.device_name) = None;
        *lock(&self.watched.problem) = None;
    }

    /// The last `history` of the device open, laid on the audio role's channels: silence while
    /// none is.
    pub(super) fn snapshot(&self, history: Duration) -> AudioSnapshot {
        match &*lock(&self.watched.ring) {
            Some(ring) => AudioSnapshot::laid_out(ring.latest(history), ring.sample_rate_in_hertz()),
            None => AudioSnapshot::silence(),
        }
    }

    pub(super) fn device_name(&self) -> Option<String> {
        lock(&self.watched.device_name).clone()
    }

    /// The input devices plugged in, as of the last listing: listed only while the input is
    /// required.
    pub(super) fn devices(&self) -> Vec<String> {
        lock(&self.watched.devices).clone()
    }

    pub(super) fn problem(&self) -> Option<Error> {
        lock(&self.watched.problem).clone()
    }

    /// Feeds the stand-in device interleaved stereo `samples`: nothing on the system's devices.
    pub(super) fn push_samples(&self, samples: &[f32]) {
        if let Some(ring) = &self.pushed {
            ring.write_interleaved(samples);
        }
    }
}

/// Opens the device wanted, then each [`DEVICE_CHECK_INTERVAL`] lists the devices, and opens it
/// again once lost or while it fails to open. Its future owns the capture: cancelled, it closes
/// the device.
#[derive(Derivative)]
#[derivative(Debug(bound = ""))]
struct WatchAudioInput<I> {
    #[derivative(Debug = "ignore")]
    inputs: Arc<I>,
    #[derivative(Debug = "ignore")]
    watched: Arc<Watched>,
    wanted: AudioInputChoice,
}

impl<I: Inputs> Task for WatchAudioInput<I> {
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

    /// What a show reacts to.
    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It opens the audio input the graph hears: cancelled, the graph would hear silence".into(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let mut capture: Option<I::Capture> = None;
        loop {
            if capture.as_ref().is_some_and(Capture::is_device_lost) {
                capture = None;
                *lock(&self.watched.ring) = None;
                *lock(&self.watched.device_name) = None;
            }
            let (listed, opened) = task
                .blocking({
                    let inputs = self.inputs.clone();
                    let wanted = self.wanted.clone();
                    let history = *lock(&self.watched.history);
                    let opens = capture.is_none();
                    move || {
                        let listed = inputs.listed();
                        let opened = opens.then(|| inputs.open(&wanted, history));
                        (listed, opened)
                    }
                })
                .await?;
            let mut problem = match listed {
                Ok(devices) => {
                    *lock(&self.watched.devices) = devices;
                    None
                }
                Err(error) => Some(error),
            };
            match opened {
                Some(Ok(opened)) => {
                    *lock(&self.watched.ring) = Some(opened.ring());
                    *lock(&self.watched.device_name) = Some(opened.device_name().to_owned());
                    capture = Some(opened);
                }
                Some(Err(error)) => problem = Some(error),
                None => {}
            }
            if let Some(capture) = &mut capture {
                capture.log_events();
                problem = capture.failure().or(problem);
            }
            *lock(&self.watched.problem) = problem;
            task.sleep(DEVICE_CHECK_INTERVAL).await;
        }
    }
}

/// The system's input devices, through cpal.
struct SystemInputs;

impl Inputs for SystemInputs {
    type Capture = AudioCapture;

    fn listed(&self) -> Result<Vec<String>> {
        capture::input_device_names()
    }

    fn open(&self, choice: &AudioInputChoice, history: Duration) -> Result<AudioCapture> {
        AudioCapture::open(choice, history)
    }
}

/// The name of [`AudioInput::stand_in`]'s one device.
const STAND_IN_DEVICE: &str = "Test input";

/// One device, which hears what a test pushes into its ring.
struct PushedInputs {
    ring: Ring,
}

struct PushedCapture {
    ring: Ring,
}

impl Inputs for PushedInputs {
    type Capture = PushedCapture;

    fn listed(&self) -> Result<Vec<String>> {
        Ok(vec![STAND_IN_DEVICE.to_owned()])
    }

    fn open(&self, choice: &AudioInputChoice, history: Duration) -> Result<PushedCapture> {
        match choice {
            AudioInputChoice::Named(name) if name != STAND_IN_DEVICE => Err(utils::user_error!(
                "the audio input '{name}' is not connected"
            )
            .fix("connect it, or pick another audio input")),
            AudioInputChoice::Default | AudioInputChoice::Named(_) => {
                self.ring.grow_to(history);
                Ok(PushedCapture {
                    ring: self.ring.clone(),
                })
            }
        }
    }
}

impl Capture for PushedCapture {
    fn ring(&self) -> Ring {
        self.ring.clone()
    }

    fn device_name(&self) -> &str {
        STAND_IN_DEVICE
    }

    fn failure(&self) -> Option<Error> {
        None
    }

    fn is_device_lost(&self) -> bool {
        false
    }

    fn log_events(&mut self) {}
}

#[cfg(test)]
mod tests;
