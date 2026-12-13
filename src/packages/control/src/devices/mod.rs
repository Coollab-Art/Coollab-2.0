mod midi;
mod virtual_controller;

use crate::{ControlEvent, DeviceName};
use midi::MidiPorts;
pub use midi::UnopenedPort;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tasks::Tasks;
use utils::{Error, lock};
pub use virtual_controller::*;

/// Every device of the process, opened once and shared by whatever reads
/// their events. Their messages arrive on threads of their own, which only
/// queue them: [`Devices::drain_events`] takes them, once per frame.
pub struct Devices {
    midi: Option<MidiPorts>,
    virtual_controller: VirtualController,
    events: Events,
}

/// Whether [`Devices`] opens the computer's MIDI ports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMidi {
    Yes,
    /// Only the virtual controller: for tests, which must not hear a
    /// controller plugged into the machine running them.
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
    /// `open_midi` says so, until dropped. Calls `wake` on each event a device sends, from the
    /// thread it arrives on: an app idle between frames runs one to read it.
    pub fn new(
        tasks: &Tasks,
        open_midi: OpenMidi,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let events = Arc::new(EventQueue {
            events: Mutex::default(),
            wake: Box::new(wake),
        });
        Self {
            midi: match open_midi {
                OpenMidi::Yes => Some(MidiPorts::watch(tasks, events.clone())),
                OpenMidi::No => None,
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

    pub fn virtual_controller(&self) -> &VirtualController {
        &self.virtual_controller
    }

    pub fn virtual_controller_mut(&mut self) -> &mut VirtualController {
        &mut self.virtual_controller
    }
}
