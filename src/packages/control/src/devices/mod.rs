mod midi;
mod virtual_controller;

use crate::{ControlEvent, DeviceName};
use midi::MidiPorts;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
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
#[derive(Default)]
struct EventQueue {
    events: Mutex<VecDeque<ControlEvent>>,
    /// Called on each event, so whoever reads them runs a frame.
    wake: Mutex<Option<Box<dyn Fn() + Send>>>,
}

type Events = Arc<EventQueue>;

impl EventQueue {
    fn push(&self, event: ControlEvent) {
        lock(&self.events).push_back(event);
        if let Some(wake) = &*lock(&self.wake) {
            wake();
        }
    }
}

impl Devices {
    /// Watches the MIDI ports on a thread of its own, opening each one plugged in,
    /// when `open_midi` says so.
    pub fn new(open_midi: OpenMidi) -> Self {
        let events = Events::default();
        Self {
            midi: match open_midi {
                OpenMidi::Yes => Some(MidiPorts::watch(events.clone())),
                OpenMidi::No => None,
            },
            virtual_controller: VirtualController::new(events.clone()),
            events,
        }
    }

    /// The events received since the last call, in order.
    pub fn drain_events(&self) -> Vec<ControlEvent> {
        lock(&self.events.events).drain(..).collect()
    }

    /// Calls `wake` on each event a device sends from then on, from the thread
    /// it arrives on: an app idle between frames runs one to read it.
    pub fn set_wake_hook(&self, wake: impl Fn() + Send + 'static) {
        *lock(&self.events.wake) = Some(Box::new(wake));
    }

    /// The devices connected now, the virtual controller first.
    pub fn connected(&self) -> Vec<DeviceName> {
        let mut connected = vec![virtual_controller::device_name()];
        if let Some(midi) = &self.midi {
            connected.extend(midi.connected());
        }
        connected
    }

    /// What went wrong opening the MIDI ports since the last call: a port another
    /// app holds, a system without MIDI. The other devices still work.
    pub fn drain_errors(&self) -> Vec<Error> {
        self.midi
            .as_ref()
            .map_or_else(Vec::new, MidiPorts::drain_errors)
    }

    pub fn virtual_controller(&self) -> &VirtualController {
        &self.virtual_controller
    }

    pub fn virtual_controller_mut(&mut self) -> &mut VirtualController {
        &mut self.virtual_controller
    }
}
