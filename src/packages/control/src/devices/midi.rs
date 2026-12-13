// See `58-MIDI Controller.md` and `355-Controller Mappings.md`
use super::Events;
use crate::{Control, ControlEvent, ControlKind, DeviceName, Motion};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskHandle, TaskKey, Tasks,
    UserCancel, Visibility, WhenUnwanted,
};
use utils::{Error, Result, debug_assert_off_ui_thread, lock, user_error};

/// The computer's MIDI ports, each opened as it is plugged in by a periodic task, which owns
/// their connections: dropping this cancels it, closing them.
pub(super) struct MidiPorts {
    watched: Arc<Watched>,
    /// `None` when the task could not be spawned, which `watched` then says.
    _task: Option<TaskHandle<()>>,
}

/// What the task watching the ports tells the others.
#[derive(Default)]
struct Watched {
    connected: Mutex<Vec<DeviceName>>,
    /// What keeps the ports from being heard, as of the last listing: a state,
    /// not a log of each second's failure.
    problem: Mutex<Option<Error>>,
}

/// How often the ports are listed again, to open those plugged in since.
const PORT_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// Where the ports come from: the system's, or a test's.
trait Ports: Send + Sync + 'static {
    type Connection: Send + 'static;

    /// The ports' names, a port whose name can't be read left out: it has no identity to map.
    fn names(&self) -> Result<Vec<String>>;

    /// Every port opened, its messages pushed to `events`, and the ports that could not be
    /// opened: the others still are.
    fn open_all(&self, events: &Events) -> (Vec<Self::Connection>, Vec<Error>);
}

impl MidiPorts {
    pub(super) fn watch(tasks: &Tasks, events: Events) -> Self {
        Self::watch_ports(tasks, Arc::new(SystemPorts), events)
    }

    fn watch_ports<P: Ports>(tasks: &Tasks, ports: Arc<P>, events: Events) -> Self {
        let watched = Arc::new(Watched::default());
        let task = tasks.spawn(WatchMidiPorts {
            ports,
            events,
            watched: watched.clone(),
        });
        let task = match task {
            Ok(task) => Some(task),
            Err(error) => {
                *lock(&watched.problem) =
                    Some(error.context("could not start watching the MIDI ports"));
                None
            }
        };
        Self {
            watched,
            _task: task,
        }
    }

    pub(super) fn connected(&self) -> Vec<DeviceName> {
        lock(&self.watched.connected).clone()
    }

    pub(super) fn problem(&self) -> Option<Error> {
        lock(&self.watched.problem).clone()
    }
}

/// Opens every port, then each [`PORT_CHECK_INTERVAL`] opens them all again when their list
/// changed. Its future owns the connections: cancelled, it drops them.
struct WatchMidiPorts<P> {
    ports: Arc<P>,
    events: Events,
    watched: Arc<Watched>,
}

impl<P> std::fmt::Debug for WatchMidiPorts<P> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("WatchMidiPorts")
    }
}

/// What one listing found.
enum Listed<C> {
    /// The same ports as the last: their connections, kept.
    Unchanged(Vec<C>),
    /// Other ports, all opened again.
    Opened {
        names: Vec<String>,
        connections: Vec<C>,
        errors: Vec<Error>,
    },
    Failed(Error),
}

impl<P: Ports> Task for WatchMidiPorts<P> {
    type Output = ();

    fn name(&self) -> String {
        "Watch the MIDI ports".into()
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

    /// A controller is what a show is played with.
    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It opens the MIDI controllers as they are plugged in: cancelled, no controller would be heard".into(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let mut connections = Vec::new();
        let mut opened_names: Option<Vec<String>> = None;
        loop {
            let listed = task
                .blocking({
                    let ports = self.ports.clone();
                    let events = self.events.clone();
                    let previous = std::mem::take(&mut connections);
                    let opened_names = opened_names.clone();
                    move || listed(&*ports, &events, previous, opened_names.as_deref())
                })
                .await?;
            match listed {
                Listed::Unchanged(kept) => connections = kept,
                Listed::Opened {
                    names,
                    connections: opened,
                    errors,
                } => {
                    connections = opened;
                    *lock(&self.watched.connected) = connected_devices(&names);
                    *lock(&self.watched.problem) = errors.into_iter().next();
                    opened_names = Some(names);
                }
                Listed::Failed(error) => {
                    lock(&self.watched.connected).clear();
                    *lock(&self.watched.problem) = Some(error);
                    // Whatever the next listing finds is then opened.
                    opened_names = Some(Vec::new());
                }
            }
            task.sleep(PORT_CHECK_INTERVAL).await;
        }
    }
}

/// The ports listed, and opened again when they are not `opened_names`, `previous` closed
/// first: a port is opened by one connection at a time.
fn listed<P: Ports>(
    ports: &P,
    events: &Events,
    previous: Vec<P::Connection>,
    opened_names: Option<&[String]>,
) -> Listed<P::Connection> {
    match ports.names() {
        Ok(names) if opened_names == Some(&names[..]) => Listed::Unchanged(previous),
        Ok(names) => {
            drop(previous);
            let (connections, errors) = ports.open_all(events);
            Listed::Opened {
                names,
                connections,
                errors,
            }
        }
        Err(error) => {
            drop(previous);
            Listed::Failed(error)
        }
    }
}

/// The system's ports, through midir.
struct SystemPorts;

impl Ports for SystemPorts {
    type Connection = midir::MidiInputConnection<()>;

    fn names(&self) -> Result<Vec<String>> {
        debug_assert_off_ui_thread("listing the MIDI ports");
        let input = new_input()?;
        Ok(input
            .ports()
            .iter()
            .filter_map(|port| input.port_name(port).ok())
            .collect())
    }

    /// Each port opened with its own `MidiInput`, which opening consumes.
    fn open_all(&self, events: &Events) -> (Vec<Self::Connection>, Vec<Error>) {
        debug_assert_off_ui_thread("opening the MIDI ports");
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
            let Ok(port_name) = input.port_name(port) else {
                continue;
            };
            let device = DeviceName(sanitized_device_name(&port_name));
            let events = events.clone();
            match input.connect(
                port,
                &port_name,
                move |_timestamp, bytes, _| {
                    if let Some(event) = parsed_event(bytes, &device) {
                        events.push(event);
                    }
                },
                (),
            ) {
                Ok(connection) => {
                    tracing::debug!("opened the MIDI port '{port_name}'");
                    connections.push(connection);
                }
                // Its kind is its whole message; the rest is the input handed back to retry with,
                // which on Linux (ALSA) can't be shared between threads, as an `Error`'s source
                // must.
                Err(error) => errors.push(
                    user_error!("{}", error.kind())
                        .context(format!("could not open the MIDI port '{port_name}'"))
                        .fix("close the other app using it, then reconnect the device"),
                ),
            }
        }
        (connections, errors)
    }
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

fn new_input() -> Result<midir::MidiInput> {
    midir::MidiInput::new("coollab").map_err(|error| {
        Error::from(error)
            .context("could not start MIDI input")
            .fix("check that the system's MIDI service runs (ALSA on Linux)")
    })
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
            Motion::ControlChange(u8::from(value)),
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

#[cfg(test)]
mod tests;
