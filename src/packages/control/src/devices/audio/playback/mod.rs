//! The playback of an audio file: heard on the default output device, and given the audio role
//! from the same frames, so what scenes react to is what is heard. A task decodes the file ahead
//! of the played position into a ring laid on the preview clock's timeline (`read_ahead.rs`); the
//! output stream's callback plays the ring at the preview's speed (`render.rs`), and the clock
//! follows the position it played. A task opens the output device, and opens it again once lost,
//! as the input's does. See `366-Audio File Playback.md`.

mod output;
mod read_ahead;
mod render;
mod shared;
#[cfg(test)]
mod tests;
mod timeline_ring;

use crate::AudioSnapshot;
use derivative::Derivative;
use output::SystemOutputs;
use read_ahead::ReadAudioAhead;
use render::Renderer;
use serde::{Deserialize, Serialize};
use shared::PlaybackShared;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskHandle, TaskKey, Tasks,
    UserCancel, Visibility, WhenUnwanted,
};
use utils::{Error, Result, lock, user_error};
use web_time::Instant;

/// What plays past the end of the project's audio file.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum AudioEnding {
    /// The file again, from its start: the time read modulo its duration.
    #[default]
    Loop,
    /// Silence, until the time is back within it.
    Silence,
}

/// The audio file to play, as the playback opens it again when it changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioFile {
    pub path: PathBuf,
    /// Bumped when the file at `path` changes: what opens it again.
    pub revision: u64,
    pub ending: AudioEnding,
}

/// The extensions of the audio files the playback reads: those whose demuxer our FFmpeg build
/// enables (`.github/scripts/build-ffmpeg.sh`).
pub const AUDIO_FILE_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "flac", "aac", "aif", "aiff", "ogg", "oga", "opus", "m4a",
];

/// The rate of [`AudioPlayback::stand_in`]'s device: another than the file's, so the tests see
/// the playback resample.
pub const STAND_IN_OUTPUT_RATE_IN_HERTZ: u32 = 44_100;

/// Called when what the playback tells changes, so an app idle between frames runs one to show it.
type Wake = Arc<dyn Fn() + Send + Sync>;

/// What the read-ahead tells of the file: its duration once opened, or why it can't be played.
struct FileStatus {
    status: Mutex<Option<Result<Option<Duration>>>>,
    wake: Wake,
}

impl FileStatus {
    fn new(wake: Wake) -> Self {
        Self {
            status: Mutex::default(),
            wake,
        }
    }

    /// Tells `status`, waking the app when it changed.
    fn publish(&self, status: Result<Option<Duration>>) {
        let shown = |status: &Option<Result<Option<Duration>>>| {
            status.as_ref().map(|status| match status {
                Ok(duration) => Ok(*duration),
                Err(error) => Err(error.to_string()),
            })
        };
        let mut current = lock(&self.status);
        let before = shown(&current);
        *current = Some(status);
        if shown(&current) != before {
            (self.wake)();
        }
    }
}

/// Where the output devices come from: the system's, or a stand-in.
trait Outputs: Send + Sync + 'static {
    /// The default output device, opened to play `shared`.
    fn open(&self, shared: Arc<PlaybackShared>) -> Result<Box<dyn OutputStream>>;

    /// Plays `device_frames` on a stand-in device: nothing on a real one, which plays on its own.
    fn advance(&self, device_frames: usize);

    /// Plugs a stand-in device in or out: nothing on a real one.
    fn set_plugged(&self, plugged: bool);
}

/// An open output device, playing until dropped.
trait OutputStream: Send + 'static {
    fn device_name(&self) -> &str;
    /// What stops it playing now, if anything: its device unplugged, another app taking it.
    fn problem(&self) -> Option<Error>;
    /// Logs what its stream went through that needs no action.
    fn log_events(&mut self);
}

/// What the task watching the output publishes, as of its last round.
#[derive(Default)]
struct OutputStatus {
    device_name: Option<String>,
    problem: Option<Error>,
}

impl OutputStatus {
    /// What a user sees of it: whether it changed is whether to wake the app.
    fn seen(&self) -> (Option<String>, Option<String>) {
        (
            self.device_name.clone(),
            self.problem.as_ref().map(Error::to_string),
        )
    }
}

/// How often a lost or failed output device is opened again.
const DEVICE_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// The project's audio file, played: decoded ahead by one task, heard through the default output
/// device another task opens - both only while a file is set.
pub struct AudioPlayback {
    outputs: Arc<dyn Outputs>,
    shared: Arc<PlaybackShared>,
    file: Option<AudioFile>,
    /// A fresh one per read-ahead task, as the input's watch.
    file_status: Arc<FileStatus>,
    read_ahead: Option<TaskHandle<()>>,
    output_status: Arc<Mutex<OutputStatus>>,
    output: Option<TaskHandle<()>>,
    wake: Wake,
}

impl AudioPlayback {
    /// Through the system's default output device, calling `wake` when what it tells changes.
    pub(crate) fn system(wake: Wake) -> Self {
        Self::of_outputs(Arc::new(SystemOutputs), wake)
    }

    /// Through one device, plugged in, stereo at [`STAND_IN_OUTPUT_RATE_IN_HERTZ`], which plays
    /// only what [`Self::advance_stand_in_output`] asks: what tests hear instead of the machine's
    /// speakers.
    pub(crate) fn stand_in(wake: Wake) -> Self {
        Self::of_outputs(Arc::new(StandInOutputs::default()), wake)
    }

    fn of_outputs(outputs: Arc<dyn Outputs>, wake: Wake) -> Self {
        Self {
            outputs,
            shared: Arc::new(PlaybackShared::new()),
            file: None,
            file_status: Arc::new(FileStatus::new(wake.clone())),
            read_ahead: None,
            output_status: Arc::default(),
            output: None,
            wake,
        }
    }

    /// Plays `file`, or nothing on `None`, closing the output device: what plays nothing holds
    /// no device. Another file - or another revision or ending of it - is read from scratch.
    pub fn set_file(&mut self, tasks: &Tasks, file: Option<&AudioFile>) {
        if self.file.as_ref() == file {
            return;
        }
        self.file = file.cloned();
        // Dropped first, so the old file's task writes no more into the ring.
        self.read_ahead = None;
        lock(&self.shared.ring).clear();
        self.file_status = Arc::new(FileStatus::new(self.wake.clone()));
        let Some(file) = file else {
            self.output = None;
            *lock(&self.output_status) = OutputStatus::default();
            return;
        };
        let read_ahead = tasks.spawn(ReadAudioAhead {
            file: file.clone(),
            shared: self.shared.clone(),
            status: self.file_status.clone(),
        });
        match read_ahead {
            Ok(task) => self.read_ahead = Some(task),
            Err(error) => self
                .file_status
                .publish(Err(error.context("could not start reading the audio file"))),
        }
        if self.output.is_none() {
            let output = tasks.spawn(WatchAudioOutput {
                outputs: self.outputs.clone(),
                shared: self.shared.clone(),
                status: self.output_status.clone(),
                wake: self.wake.clone(),
            });
            match output {
                Ok(task) => self.output = Some(task),
                Err(error) => {
                    lock(&self.output_status).problem =
                        Some(error.context("could not start watching the audio output"));
                }
            }
        }
    }

    /// Plays or pauses, at `speed` - how many seconds of the file a second of real time plays,
    /// resampled, so the pitch follows -, keeping `history` behind the position for the analysis.
    pub fn drive(&self, playing: bool, speed: f64, history: Duration) {
        self.shared.set_playing(playing);
        self.shared.set_speed(speed);
        self.shared.set_history(history);
    }

    /// Moves the playback to `time_in_nanoseconds` on the clock's timeline.
    pub fn seek(&self, time_in_nanoseconds: i64) {
        self.shared.seek(time_in_nanoseconds);
    }

    /// The time heard at `now`, on the clock's timeline, while the output device plays the file:
    /// what the preview's clock follows. `None` while paused, or with no output device.
    pub fn heard_time_in_nanoseconds(&self, now: Instant) -> Option<i64> {
        self.file.as_ref()?;
        self.shared.heard_time_in_nanoseconds(now)
    }

    /// The `history` of the file ending at `end_in_nanoseconds` on the clock's timeline, laid on
    /// the audio role's channels: silence where it is not decoded yet, before the file's start
    /// and, with [`AudioEnding::Silence`], past its end.
    pub fn snapshot(&self, end_in_nanoseconds: i64, history: Duration) -> AudioSnapshot {
        self.shared.snapshot(end_in_nanoseconds, history)
    }

    /// Whether [`Self::snapshot`] of the same window is the file's: else it is silence where the
    /// file is not decoded yet, which a paused preview would keep hearing.
    pub fn holds(&self, end_in_nanoseconds: i64, history: Duration) -> bool {
        self.shared.holds(end_in_nanoseconds, history)
    }

    /// How long the file plays, once it is open and says.
    pub fn file_duration(&self) -> Option<Duration> {
        match &*lock(&self.file_status.status) {
            Some(Ok(duration)) => *duration,
            Some(Err(_)) | None => None,
        }
    }

    /// Why the file can't be played, if it can't.
    pub fn file_problem(&self) -> Option<Error> {
        match &*lock(&self.file_status.status) {
            Some(Err(error)) => Some(error.clone()),
            Some(Ok(_)) | None => None,
        }
    }

    /// The name of the output device playing the file, if one is.
    pub fn output_device_name(&self) -> Option<String> {
        lock(&self.output_status).device_name.clone()
    }

    /// What keeps the file from being heard now, if anything: no output device, one lost.
    pub fn output_problem(&self) -> Option<Error> {
        lock(&self.output_status).problem.clone()
    }

    /// Plays `device_frames` on the stand-in output of `OpenDevices::No`: nothing on the
    /// machine's own.
    pub fn advance_stand_in_output(&self, device_frames: usize) {
        self.outputs.advance(device_frames);
    }

    /// Plugs the stand-in output in or out: nothing on the machine's own.
    pub fn set_stand_in_output_plugged(&self, plugged: bool) {
        self.outputs.set_plugged(plugged);
    }
}

/// Opens the default output device, then each [`DEVICE_CHECK_INTERVAL`] opens it again once it
/// stopped or while it fails to open. Its future owns the stream: cancelled, it closes the device.
#[derive(Derivative)]
#[derivative(Debug)]
struct WatchAudioOutput {
    #[derivative(Debug = "ignore")]
    outputs: Arc<dyn Outputs>,
    #[derivative(Debug = "ignore")]
    shared: Arc<PlaybackShared>,
    #[derivative(Debug = "ignore")]
    status: Arc<Mutex<OutputStatus>>,
    #[derivative(Debug = "ignore")]
    wake: Wake,
}

/// An output stream, which tells the playback while it is open.
struct OpenStream {
    stream: Box<dyn OutputStream>,
    shared: Arc<PlaybackShared>,
}

impl Drop for OpenStream {
    fn drop(&mut self) {
        self.shared.set_stream_open(false);
    }
}

impl Task for WatchAudioOutput {
    type Output = ();

    fn name(&self) -> String {
        "Watch the audio output".into()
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

    /// Wanted by the playback holding its handle.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    /// Keeps running during a performance: the song plays on.
    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It opens the device the project's song plays on: cancelled, it would be silent"
                .into(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let mut stream: Option<OpenStream> = None;
        loop {
            let stopped = stream.as_ref().and_then(|open| open.stream.problem());
            if stopped.is_some() {
                stream = None;
            }
            let opened = match stream {
                Some(_) => None,
                None => {
                    let outputs = self.outputs.clone();
                    let shared = self.shared.clone();
                    Some(task.blocking(move || outputs.open(shared)).await?)
                }
            };
            self.publish(opened, &mut stream, stopped);
            task.sleep(DEVICE_CHECK_INTERVAL).await;
        }
    }
}

impl WatchAudioOutput {
    /// Tells what this round found: the device opened - kept in `stream` -, and the problem if
    /// any, `stopped` the one of a stream this round dropped. Wakes the app when what a user sees
    /// of it changed.
    fn publish(
        &self,
        opened: Option<Result<Box<dyn OutputStream>>>,
        stream: &mut Option<OpenStream>,
        stopped: Option<Error>,
    ) {
        let mut problem = None;
        match opened {
            Some(Ok(opened)) => {
                self.shared.set_stream_open(true);
                *stream = Some(OpenStream {
                    stream: opened,
                    shared: self.shared.clone(),
                });
            }
            Some(Err(error)) => problem = Some(error),
            None => {}
        }
        if let Some(open) = stream {
            open.stream.log_events();
            problem = open.stream.problem().or(problem);
        }
        let mut status = lock(&self.status);
        let seen = status.seen();
        status.device_name = (stream.as_ref()).map(|open| open.stream.device_name().to_owned());
        // Until a round sees the device reopened.
        status.problem = problem.or(stopped);
        if status.seen() != seen {
            (self.wake)();
        }
    }
}

/// The name of [`AudioPlayback::stand_in`]'s one device.
const STAND_IN_DEVICE: &str = "Test output";

/// One output device, which plays only when a test says.
#[derive(Default)]
struct StandInOutputs {
    /// The open stream's, `None` while none is.
    renderer: Arc<Mutex<Option<Renderer>>>,
    unplugged: Arc<AtomicBool>,
}

struct StandInStream {
    renderer: Arc<Mutex<Option<Renderer>>>,
    unplugged: Arc<AtomicBool>,
}

impl Outputs for StandInOutputs {
    fn open(&self, shared: Arc<PlaybackShared>) -> Result<Box<dyn OutputStream>> {
        if self.unplugged.load(Ordering::SeqCst) {
            return Err(user_error!("no audio output device")
                .fix("connect speakers or headphones: the song plays once one is"));
        }
        *lock(&self.renderer) = Some(Renderer::new(shared, STAND_IN_OUTPUT_RATE_IN_HERTZ, 2));
        Ok(Box::new(StandInStream {
            renderer: self.renderer.clone(),
            unplugged: self.unplugged.clone(),
        }))
    }

    fn advance(&self, device_frames: usize) {
        if let Some(renderer) = &mut *lock(&self.renderer) {
            let mut output = vec![0.0_f32; 2 * device_frames];
            renderer.render(&mut output, None, Duration::ZERO, |sample| sample);
        }
    }

    fn set_plugged(&self, plugged: bool) {
        (self.unplugged).store(!plugged, Ordering::SeqCst);
    }
}

impl OutputStream for StandInStream {
    fn device_name(&self) -> &str {
        STAND_IN_DEVICE
    }

    fn problem(&self) -> Option<Error> {
        (self.unplugged.load(Ordering::SeqCst)).then(|| {
            user_error!("the audio output '{STAND_IN_DEVICE}' was unplugged")
                .fix("connect it again: it reopens on its own")
        })
    }

    fn log_events(&mut self) {}
}

impl Drop for StandInStream {
    fn drop(&mut self) {
        *lock(&self.renderer) = None;
    }
}
