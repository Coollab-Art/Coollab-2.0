mod audio;
mod midi;
#[cfg(test)]
mod test_support;
mod virtual_controller;

use crate::{ControlEvent, DeviceName};
use audio::AudioInput;
pub use audio::{
    AudioEnding, AudioFile, AudioInputChoice, AudioInputDevice, AudioPlayback, AudioSnapshot,
    STAND_IN_OUTPUT_RATE_IN_HERTZ,
};
pub use media::AUDIO_FILE_EXTENSIONS;
use midi::MidiPorts;
pub use midi::UnopenedPort;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tasks::Tasks;
use utils::{Error, lock};
pub use virtual_controller::*;

/// Every device of the process, shared by whatever reads it: the MIDI ports, opened once each
/// is plugged in, whose messages arrive on threads of their own, which only queue them -
/// [`Devices::drain_events`] takes them, once per frame -, and the audio input, open only while
/// kept open, whose samples go into a ring a driver reads a snapshot of, and the playback of an
/// audio file, heard on the output device while a file is set.
pub struct Devices {
    midi: Option<MidiPorts>,
    audio_input: AudioInput,
    audio_playback: AudioPlayback,
    virtual_controller: VirtualController,
    events: Events,
}

/// Which device the audio role hears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeardAudio {
    /// The audio input.
    Live,
    /// The file the playback plays ([`AudioPlayback::set_file`]).
    File,
}

/// Whether [`Devices`] opens the computer's devices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenDevices {
    Yes,
    /// Only the virtual controller, a stand-in audio input fed by
    /// [`Devices::push_audio_input_samples`], and a stand-in audio output playing what
    /// [`AudioPlayback::advance_stand_in_output`] asks: for tests, which must not hear a
    /// controller or a microphone of the machine running them, nor play on its speakers.
    No,
}

/// The queue every device pushes its events into, from its own thread.
struct EventQueue {
    events: Mutex<VecDeque<ControlEvent>>,
    /// Called on each event, so whoever reads them runs a frame.
    wake: Box<dyn Fn() + Send + Sync>,
}

type Events = Arc<EventQueue>;

impl EventQueue {
    fn push(&self, event: ControlEvent) {
        lock(&self.events).push_back(event);
        (self.wake)();
    }
}

impl Devices {
    /// Watches the MIDI ports with a task of `tasks`, opening each one plugged in, and plays on
    /// the system's output device, when `open_devices` says so, until dropped; else hears the
    /// virtual controller and a stand-in audio input only, and plays on a stand-in output. Calls
    /// `wake` on each event a device sends, from the thread it arrives on, and when what the audio
    /// input or the playback tells changes: an app idle between frames runs one to read it. The
    /// audio input opens once kept open ([`Self::keep_audio_input_open`]), the output once a file
    /// plays ([`AudioPlayback::set_file`]).
    pub fn new(
        tasks: &Tasks,
        open_devices: OpenDevices,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let events = Arc::new(EventQueue {
            events: Mutex::default(),
            wake: Box::new({
                let wake = wake.clone();
                move || wake()
            }),
        });
        Self {
            midi: match open_devices {
                OpenDevices::Yes => Some(MidiPorts::watch(tasks, events.clone())),
                OpenDevices::No => None,
            },
            audio_input: match open_devices {
                OpenDevices::Yes => AudioInput::system(wake.clone()),
                OpenDevices::No => AudioInput::stand_in(wake.clone()),
            },
            audio_playback: match open_devices {
                OpenDevices::Yes => AudioPlayback::system(wake),
                OpenDevices::No => AudioPlayback::stand_in(wake),
            },
            virtual_controller: VirtualController::new(events.clone()),
            events,
        }
    }

    /// Queues `event` as a device would send it: what a test plays a MIDI controller with.
    pub fn push_event(&self, event: ControlEvent) {
        self.events.push(event);
    }

    /// The events received since the last call, in order.
    pub fn drain_events(&self) -> Vec<ControlEvent> {
        lock(&self.events.events).drain(..).collect()
    }

    /// The devices connected now, the virtual controller first.
    pub fn connected(&self) -> Vec<DeviceName> {
        let mut connected = vec![virtual_controller::device_name()];
        if let Some(midi) = &self.midi {
            connected.extend(midi.connected());
        }
        connected
    }

    /// What keeps MIDI ports from being heard now, if anything, as one: a system without MIDI,
    /// else the ports that could not be opened - another app holding one. The other devices
    /// still work.
    pub fn midi_problem(&self) -> Option<Error> {
        self.midi.as_ref().and_then(MidiPorts::problem)
    }

    /// The MIDI ports plugged in that could not be opened now, each with why: what
    /// [`Self::midi_problem`] combines, listed one by one for a list of the devices, where one
    /// looks when a controller is missing, while the problem is a warning seen with no such list
    /// open.
    pub fn unopened_midi_ports(&self) -> Arc<[UnopenedPort]> {
        (self.midi.as_ref()).map_or_else(Arc::default, MidiPorts::unopened)
    }

    /// Makes `wanted` the audio input to open: reopened at once while kept open.
    pub fn set_audio_input(&mut self, tasks: &Tasks, wanted: &AudioInputChoice) {
        self.audio_input.set_wanted(tasks, wanted);
    }

    /// Keeps the audio input open, its ring holding `history` at least, or closes it on `None`:
    /// what nothing reads holds no microphone, and asks for no permission.
    pub fn keep_audio_input_open(&mut self, tasks: &Tasks, history: Option<Duration>) {
        self.audio_input.keep_open(tasks, history);
    }

    /// Lists the audio input devices plugged in while `listing`, for
    /// [`Self::audio_input_devices`]: only while someone looks at them, listing being slow on some
    /// systems.
    pub fn set_audio_input_listing(&mut self, listing: bool) {
        self.audio_input.set_device_listing(listing);
    }

    /// The `history` of the audio `heard` ending at `end_in_nanoseconds` on the clock's timeline:
    /// the input's latest, or the window of the file playing there; and whether it is all decoded,
    /// a file's window being silence where it is not decoded yet.
    pub fn heard_audio(
        &self,
        heard: HeardAudio,
        end_in_nanoseconds: i64,
        history: Duration,
    ) -> (AudioSnapshot, bool) {
        match heard {
            HeardAudio::Live => (self.audio_input.snapshot(history), true),
            HeardAudio::File => self.audio_playback.snapshot(end_in_nanoseconds, history),
        }
    }

    /// The name of the audio input open, if one is.
    pub fn audio_input_name(&self) -> Option<String> {
        self.audio_input.device_name()
    }

    /// The audio input devices plugged in, listed while the input is kept open and
    /// [`Self::set_audio_input_listing`] asks for them.
    pub fn audio_input_devices(&self) -> Vec<AudioInputDevice> {
        self.audio_input.devices()
    }

    /// What keeps the audio input from being heard now, if anything.
    pub fn audio_input_problem(&self) -> Option<Error> {
        self.audio_input.problem()
    }

    /// Feeds the stand-in audio input of [`OpenDevices::No`] interleaved stereo `samples`, at
    /// `slots::SILENT_SAMPLE_RATE_IN_HERTZ`: nothing on the machine's own.
    pub fn push_audio_input_samples(&self, samples: &[f32]) {
        self.audio_input.push_samples(samples);
    }

    /// The playback of the project's audio file.
    pub fn audio_playback(&self) -> &AudioPlayback {
        &self.audio_playback
    }

    pub fn audio_playback_mut(&mut self) -> &mut AudioPlayback {
        &mut self.audio_playback
    }

    pub fn virtual_controller(&self) -> &VirtualController {
        &self.virtual_controller
    }

    pub fn virtual_controller_mut(&mut self) -> &mut VirtualController {
        &mut self.virtual_controller
    }
}
