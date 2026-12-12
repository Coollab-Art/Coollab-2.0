// See `58-MIDI Controller.md`
use super::Events;
use crate::{Control, ControlEvent, ControlKind, DeviceName, Motion};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use utils::{Error, Result, ResultExt, lock, user_error};

/// The computer's MIDI ports, each opened as it is plugged in, watched on a
/// thread of its own: listing and opening a port can block, never the frame.
pub(super) struct MidiPorts {
    watched: Arc<Watched>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// What the watching thread tells the others.
#[derive(Default)]
struct Watched {
    connected: Mutex<Vec<DeviceName>>,
    errors: Mutex<Vec<Error>>,
}

/// How often the ports are listed again, to open those plugged in since.
const PORT_CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// How often the thread looks whether it should stop: dropping the ports waits
/// at most this long.
const STOP_CHECK_INTERVAL: Duration = Duration::from_millis(50);

impl MidiPorts {
    pub(super) fn watch(events: Events) -> Self {
        let watched = Arc::new(Watched::default());
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("MIDI ports".into())
            .spawn({
                let watched = watched.clone();
                let stop = stop.clone();
                move || watch_ports(&events, &watched, &stop)
            });
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(error) => {
                lock(&watched.errors)
                    .push(Error::from(error).context("could not start watching the MIDI ports"));
                None
            }
        };
        Self {
            watched,
            stop,
            thread,
        }
    }

    pub(super) fn connected(&self) -> Vec<DeviceName> {
        lock(&self.watched.connected).clone()
    }

    pub(super) fn drain_errors(&self) -> Vec<Error> {
        lock(&self.watched.errors).drain(..).collect()
    }
}

impl Drop for MidiPorts {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // A panic there has already ended the program (`192-Task System.md`).
            let _ = thread.join();
        }
    }
}

/// Opens every port, then every second opens them all again when their list
/// changed, until `stop`.
fn watch_ports(events: &Events, watched: &Watched, stop: &AtomicBool) {
    let mut connections = Vec::new();
    let mut opened_names: Option<Vec<String>> = None;
    while !stop.load(Ordering::Relaxed) {
        match port_names() {
            Ok(names) if opened_names.as_ref() != Some(&names) => {
                connections.clear();
                let (opened, errors) = open_ports(events);
                connections = opened;
                *lock(&watched.connected) = connected_devices(&names);
                lock(&watched.errors).extend(errors);
                opened_names = Some(names);
            }
            Ok(_) => {}
            Err(error) => {
                // Reported once, not every second.
                if opened_names.is_some() || lock(&watched.connected).is_empty() {
                    lock(&watched.errors).push(error);
                }
                connections.clear();
                lock(&watched.connected).clear();
                opened_names = Some(Vec::new());
            }
        }
        let mut waited = Duration::ZERO;
        while waited < PORT_CHECK_INTERVAL && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(STOP_CHECK_INTERVAL);
            waited += STOP_CHECK_INTERVAL;
        }
    }
}

fn port_names() -> Result<Vec<String>> {
    let input = new_input()?;
    Ok(input
        .ports()
        .iter()
        .map(|port| input.port_name(port).unwrap_or_else(|_| "Unknown".into()))
        .collect())
}

fn connected_devices(port_names: &[String]) -> Vec<DeviceName> {
    let mut devices: Vec<_> = port_names
        .iter()
        .map(|port_name| DeviceName(sanitized_device_name(port_name)))
        .collect();
    devices.sort();
    devices.dedup();
    devices
}

/// Each port opened with its own `MidiInput`, which opening consumes. Also the
/// ports that could not be opened: the others still are.
fn open_ports(events: &Events) -> (Vec<midir::MidiInputConnection<()>>, Vec<Error>) {
    let mut connections = Vec::new();
    let mut errors = Vec::new();
    let port_count = match new_input() {
        Ok(input) => input.ports().len(),
        Err(error) => return (connections, vec![error]),
    };
    for port_index in 0..port_count {
        let input = match new_input() {
            Ok(input) => input,
            Err(error) => {
                errors.push(error);
                continue;
            }
        };
        let ports = input.ports();
        let Some(port) = ports.get(port_index) else {
            continue; // Unplugged since it was listed
        };
        let port_name = input
            .port_name(port)
            .unwrap_or_else(|_| "Unknown".to_string());
        let device = DeviceName(sanitized_device_name(&port_name));
        let events = events.clone();
        match input.connect(
            port,
            &port_name,
            move |_timestamp, bytes, _| {
                if let Some(event) = parsed_event(bytes, &device) {
                    lock(&events).push_back(event);
                }
            },
            (),
        ) {
            Ok(connection) => {
                tracing::debug!("opened the MIDI port '{port_name}'");
                connections.push(connection);
            }
            Err(error) => errors.push(
                user_error!("could not open the MIDI port '{port_name}': {error}")
                    .fix("close the other app using it, then reconnect the device"),
            ),
        }
    }
    (connections, errors)
}

fn new_input() -> Result<midir::MidiInput> {
    midir::MidiInput::new("coollab").context("could not start MIDI input")
}

/// What raw MIDI bytes say a control did, for the messages a mapping reads.
fn parsed_event(bytes: &[u8], device: &DeviceName) -> Option<ControlEvent> {
    let message = wmidi::MidiMessage::try_from(bytes).ok()?;
    let (channel, kind, motion) = match message {
        // A note on of velocity 0 is a note off (the MIDI specification).
        wmidi::MidiMessage::NoteOn(channel, note, velocity) => (
            channel,
            ControlKind::Note(u8::from(note)),
            if u8::from(velocity) == 0 {
                Motion::Release
            } else {
                Motion::Press
            },
        ),
        wmidi::MidiMessage::NoteOff(channel, note, _) => {
            (channel, ControlKind::Note(u8::from(note)), Motion::Release)
        }
        wmidi::MidiMessage::ProgramChange(channel, program) => (
            channel,
            ControlKind::ProgramChange(u8::from(program)),
            Motion::Press,
        ),
        wmidi::MidiMessage::ControlChange(channel, control, value) => (
            channel,
            ControlKind::ControlChange(u8::from(control)),
            Motion::Position(f64::from(u8::from(value)) / 127.0),
        ),
        wmidi::MidiMessage::PitchBendChange(channel, pitch_bend) => (
            channel,
            ControlKind::PitchBend,
            Motion::Position(f64::from(u16::from(pitch_bend)) / 16383.0),
        ),
        _ => return None,
    };
    Some(ControlEvent {
        control: Control {
            device: device.clone(),
            channel: channel.index(),
            kind,
        },
        motion,
    })
}

/// The port's name without the ALSA client:port suffix on Linux (" 20:0" of
/// "Device:Port 20:0"), so a device plugged into another port keeps its name,
/// and its mappings.
fn sanitized_device_name(port_name: &str) -> String {
    #[cfg(target_os = "linux")]
    {
        if let Some(last_space) = port_name.rfind(' ') {
            let suffix = &port_name[last_space + 1..];
            if suffix.contains(':')
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b':')
            {
                return port_name[..last_space].to_string();
            }
        }
        port_name.to_string()
    }
    #[cfg(not(target_os = "linux"))]
    {
        port_name.to_string()
    }
}
