mod audio;
mod midi;
mod virtual_controller;

use crate::{ControlEvent, DeviceName};
use audio::AudioInput;
pub use audio::{AudioInputChoice, AudioSnapshot};
use midi::MidiPorts;
pub use midi::UnopenedPort;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tasks::Tasks;
use utils::{Error, lock};
pub use virtual_controller::*;

/// Every device of the process, opened once and shared by whatever reads
/// their events. Their messages arrive on threads of their own, which only
/// queue them: [`Devices::drain_events`] takes them, once per frame. The
/// audio input's samples go into a ring a driver reads a snapshot of.
pub struct Devices {
    midi: Option<MidiPorts>,
    audio: AudioInput,
    virtual_controller: VirtualController,
    events: Events,
}

/// Whether [`Devices`] opens the computer's devices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenDevices {
    Yes,
    /// Only the virtual controller, and a stand-in audio input fed by
    /// [`Devices::push_audio_samples`]: for tests, which must not hear a
    /// controller or a microphone of the machine running them.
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
    /// Watches the MIDI ports with a task of `tasks`, opening each one plugged in, when
    /// `open_devices` says so, until dropped. Calls `wake` on each event a device sends, from the
    /// thread it arrives on: an app idle between frames runs one to read it. The audio input
    /// opens once required ([`Self::require_audio`]).
    pub fn new(
        tasks: &Tasks,
        open_devices: OpenDevices,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let events = Arc::new(EventQueue {
            events: Mutex::default(),
            wake: Box::new(wake),
        });
        Self {
            midi: match open_devices {
                OpenDevices::Yes => Some(MidiPorts::watch(tasks, events.clone())),
                OpenDevices::No => None,
            },
            audio: match open_devices {
                OpenDevices::Yes => AudioInput::system(),
                OpenDevices::No => AudioInput::stand_in(),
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

    /// Opens `wanted` as the audio input, instead of the device open now: at once while it is
    /// required.
    pub fn set_audio_input(&mut self, tasks: &Tasks, wanted: &AudioInputChoice) {
        self.audio.set_wanted(tasks, wanted);
    }

    /// Keeps the audio input open, its ring holding `history` at least, or closes it on `None`:
    /// what nothing reads holds no microphone, and asks for no permission.
    pub fn require_audio(&mut self, tasks: &Tasks, history: Option<Duration>) {
        self.audio.require(tasks, history);
    }

    /// The last `history` of the audio input: silence while none is open.
    pub fn audio_snapshot(&self, history: Duration) -> AudioSnapshot {
        self.audio.snapshot(history)
    }

    /// The name of the audio input open, if one is.
    pub fn audio_device_name(&self) -> Option<String> {
        self.audio.device_name()
    }

    /// The audio input devices plugged in, listed while the input is required.
    pub fn audio_devices(&self) -> Vec<String> {
        self.audio.devices()
    }

    /// What keeps the audio input from being heard now, if anything.
    pub fn audio_problem(&self) -> Option<Error> {
        self.audio.problem()
    }

    /// Feeds the stand-in audio input of [`OpenDevices::No`] interleaved stereo `samples`, at
    /// 48 kHz: nothing on the machine's own.
    pub fn push_audio_samples(&self, samples: &[f32]) {
        self.audio.push_samples(samples);
    }

    pub fn virtual_controller(&self) -> &VirtualController {
        &self.virtual_controller
    }

    pub fn virtual_controller_mut(&mut self) -> &mut VirtualController {
        &mut self.virtual_controller
    }
}
