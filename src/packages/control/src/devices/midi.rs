// See `58-MIDI Controller.md` and `355-Controller Mappings.md`
use super::Events;
use crate::{Control, ControlEvent, ControlKind, DeviceName, Motion};
use derivative::Derivative;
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

/// A MIDI port listed that could not be opened, and why: mostly another app holding it.
#[derive(Debug)]
pub struct UnopenedPort {
    pub device: DeviceName,
    pub error: Error,
}

/// What the task watching the ports tells the others, as of the last listing: a state, not a log
/// of each second's failure.
#[derive(Default)]
struct Watched {
    /// The devices of the ports opened.
    connected: Mutex<Vec<DeviceName>>,
    /// The ports listed that could not be opened: shared, so reading them clones no error.
    unopened: Mutex<Arc<[UnopenedPort]>>,
    /// What keeps ports from being heard, as one: the system's MIDI input not started, the task
    /// not started, else the ports that could not be opened.
    problem: Mutex<Option<Error>>,
}

/// How often the ports are listed again, to open those plugged in since, or that failed to.
const PORT_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// Where the ports come from: the system's, or a test's.
trait Ports: Send + Sync + 'static {
    type Connection: Send + 'static;

    /// The ports plugged in, a port whose name can't be read left out: it has no identity to
    /// map. Errs when the system's MIDI input can't be started.
    fn listed(&self) -> Result<Vec<ListedPort>>;

    /// `port` opened, its messages pushed to `events`, each by its name: `None` when it was
    /// unplugged, or the ports reordered, since it was listed. Errs when it can't be opened:
    /// mostly another app holding it, or the system's MIDI input not started.
    fn open(&self, port: &ListedPort, events: &Events) -> Result<Option<Self::Connection>>;
}

/// A port as it was listed: its place among the system's ports, which opening it takes, and its
/// name.
#[derive(Clone, Debug)]
struct ListedPort {
    index: usize,
    name: String,
}

/// The ports opened, each with its name.
type Opened<Connection> = Vec<(String, Connection)>;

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

    pub(super) fn unopened(&self) -> Arc<[UnopenedPort]> {
        lock(&self.watched.unopened).clone()
    }

    pub(super) fn problem(&self) -> Option<Error> {
        lock(&self.watched.problem).clone()
    }
}

/// Opens every port, then each [`PORT_CHECK_INTERVAL`] closes those unplugged and opens those
/// plugged in since, or that failed to open: the others stay open. Its future owns the
/// connections: cancelled, it drops them.
#[derive(Derivative)]
#[derivative(Debug(bound = ""))]
struct WatchMidiPorts<P> {
    #[derivative(Debug = "ignore")]
    ports: Arc<P>,
    #[derivative(Debug = "ignore")]
    events: Events,
    #[derivative(Debug = "ignore")]
    watched: Arc<Watched>,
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
        loop {
            let (opened, unopened) = task
                .blocking({
                    let ports = self.ports.clone();
                    let events = self.events.clone();
                    let opened = std::mem::take(&mut connections);
                    move || list_and_reopen(&*ports, &events, opened)
                })
                .await?;
            let names: Vec<&str> = opened.iter().map(|(name, _)| name.as_str()).collect();
            *lock(&self.watched.connected) = connected_devices(&names);
            let (unopened, problem) = match unopened {
                Ok(unopened) => {
                    let errors = unopened.iter().map(|port| port.error.clone()).collect();
                    (unopened, combined(errors))
                }
                Err(error) => (Vec::new(), Some(error)),
            };
            *lock(&self.watched.unopened) = unopened.into();
            *lock(&self.watched.problem) = problem;
            connections = opened;
            task.sleep(PORT_CHECK_INTERVAL).await;
        }
    }
}

/// The ports listed: those of `opened` no longer listed closed, and those listed but not opened,
/// plugged in since or failing to open the last time, opened, with those that still fail. Errs,
/// every connection of `opened` kept, when the system's MIDI input can't be started.
fn list_and_reopen<P: Ports>(
    ports: &P,
    events: &Events,
    mut opened: Opened<P::Connection>,
) -> (Opened<P::Connection>, Result<Vec<UnopenedPort>>) {
    let mut unclaimed = match ports.listed() {
        Ok(listed) => listed,
        Err(error) => return (opened, Err(error)),
    };
    // One listed port of its name for each connection kept: two identical devices share one.
    opened.retain(|(name, _)| {
        let listed = unclaimed.iter().position(|port| port.name == *name);
        listed.map(|index| unclaimed.remove(index)).is_some()
    });
    let mut unopened = Vec::new();
    for port in unclaimed {
        match ports.open(&port, events) {
            Ok(Some(connection)) => opened.push((port.name, connection)),
            // Opened at the next listing.
            Ok(None) => {}
            Err(error) => unopened.push(UnopenedPort {
                device: DeviceName(sanitized_device_name(&port.name)),
                error: error.context(format!("could not open the MIDI port '{}'", port.name)),
            }),
        }
    }
    (opened, Ok(unopened))
}

/// `errors` as the one problem the ports have.
fn combined(mut errors: Vec<Error>) -> Option<Error> {
    match errors.len() {
        0 | 1 => errors.pop(),
        _ => Some(Error::with_children(
            "could not open some MIDI ports",
            errors,
        )),
    }
}

/// The system's ports, through midir.
struct SystemPorts;

impl Ports for SystemPorts {
    type Connection = midir::MidiInputConnection<()>;

    fn listed(&self) -> Result<Vec<ListedPort>> {
        debug_assert_off_ui_thread("listing the MIDI ports");
        let input = new_input()?;
        let ports = input.ports();
        Ok((ports.iter().enumerate())
            .filter_map(|(index, port)| {
                let name = input.port_name(port).ok()?;
                Some(ListedPort { index, name })
            })
            .collect())
    }

    /// With a `MidiInput` of its own, which opening consumes.
    fn open(&self, port: &ListedPort, events: &Events) -> Result<Option<Self::Connection>> {
        debug_assert_off_ui_thread("opening a MIDI port");
        let input = new_input()?;
        let ports = input.ports();
        let Some(system_port) = (ports.get(port.index)).filter(|system_port| {
            input
                .port_name(system_port)
                .is_ok_and(|name| name == port.name)
        }) else {
            return Ok(None);
        };
        let device = DeviceName(sanitized_device_name(&port.name));
        let events = events.clone();
        let connection = input.connect(
            system_port,
            &port.name,
            move |_timestamp, bytes, _| {
                if let Some(event) = parsed_event(bytes, &device) {
                    events.push(event);
                }
            },
            (),
        );
        match connection {
            Ok(connection) => {
                tracing::debug!("opened the MIDI port '{}'", port.name);
                Ok(Some(connection))
            }
            // Its kind is its whole message; the rest is the input handed back to retry with,
            // which on Linux (ALSA) can't be shared between threads, as an `Error`'s source
            // must.
            Err(error) => Err(user_error!("{}", error.kind())
                .fix("close the other app using it: it is opened again within a second")),
        }
    }
}

fn connected_devices(port_names: &[&str]) -> Vec<DeviceName> {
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
            Motion::ControlChange(value),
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
