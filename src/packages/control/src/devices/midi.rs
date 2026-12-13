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
#[derive(Clone, Debug)]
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
    /// The ports listed that could not be opened.
    unopened: Mutex<Vec<UnopenedPort>>,
    /// What keeps every port from being heard: the ports not listed, the task not started.
    problem: Mutex<Option<Error>>,
}

/// How often the ports are listed again, to open those plugged in since, or that failed to.
const PORT_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// Where the ports come from: the system's, or a test's.
trait Ports: Send + Sync + 'static {
    type Connection: Send + 'static;

    /// The ports' names, a port whose name can't be read left out: it has no identity to map.
    fn names(&self) -> Result<Vec<String>>;

    /// Every port opened but those of `opened`, one port of each name it lists, their messages
    /// pushed to `events`, each by its name, and the ports that could not be opened: the
    /// others still are. Errs when none can be.
    fn open_others(
        &self,
        opened: &[String],
        events: &Events,
    ) -> Result<(Opened<Self::Connection>, Unopened)>;
}

/// The ports opened, each with its name.
type Opened<Connection> = Vec<(String, Connection)>;

/// The ports that could not be opened, each with its name.
type Unopened = Vec<(String, Error)>;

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

    pub(super) fn unopened(&self) -> Vec<UnopenedPort> {
        lock(&self.watched.unopened).clone()
    }

    /// What keeps every port from being heard, else the ports that could not be opened, as one.
    pub(super) fn problem(&self) -> Option<Error> {
        lock(&self.watched.problem).clone().or_else(|| {
            let unopened = lock(&self.watched.unopened);
            combined(unopened.iter().map(|port| port.error.clone()).collect())
        })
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
            let listed = task
                .blocking({
                    let ports = self.ports.clone();
                    let events = self.events.clone();
                    let opened = std::mem::take(&mut connections);
                    move || list_and_reopen(&*ports, &events, opened)
                })
                .await?;
            match listed {
                Ok((opened, unopened)) => {
                    let names: Vec<&str> = opened.iter().map(|(name, _)| name.as_str()).collect();
                    *lock(&self.watched.connected) = connected_devices(&names);
                    *lock(&self.watched.unopened) = (unopened.into_iter())
                        .map(|(name, error)| UnopenedPort {
                            device: DeviceName(sanitized_device_name(&name)),
                            error,
                        })
                        .collect();
                    *lock(&self.watched.problem) = None;
                    connections = opened;
                }
                Err(error) => {
                    lock(&self.watched.connected).clear();
                    lock(&self.watched.unopened).clear();
                    *lock(&self.watched.problem) = Some(error);
                }
            }
            task.sleep(PORT_CHECK_INTERVAL).await;
        }
    }
}

/// The ports listed: those of `opened` no longer listed closed, and those listed but not opened,
/// plugged in since or failing to open the last time, opened, with those that still fail. Every
/// port closed when they can't be listed, or none can be opened.
fn list_and_reopen<P: Ports>(
    ports: &P,
    events: &Events,
    mut opened: Opened<P::Connection>,
) -> Result<(Opened<P::Connection>, Unopened)> {
    let mut unopened = ports.names()?;
    // One listed port of its name for each connection kept: two identical devices share one.
    opened.retain(|(name, _)| {
        let listed = unopened.iter().position(|unopened| unopened == name);
        listed.map(|index| unopened.swap_remove(index)).is_some()
    });
    if unopened.is_empty() {
        return Ok((opened, Vec::new()));
    }
    let kept: Vec<String> = opened.iter().map(|(name, _)| name.clone()).collect();
    let (newly_opened, unopened) = ports.open_others(&kept, events)?;
    opened.extend(newly_opened);
    Ok((opened, unopened))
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
    fn open_others(
        &self,
        opened: &[String],
        events: &Events,
    ) -> Result<(Opened<Self::Connection>, Unopened)> {
        debug_assert_off_ui_thread("opening the MIDI ports");
        let mut connections = Vec::new();
        let mut unopened = Vec::new();
        let listed: Vec<Option<String>> = {
            let input = new_input()?;
            (input.ports().iter())
                .map(|port| input.port_name(port).ok())
                .collect()
        };
        let mut unclaimed: Vec<&String> = opened.iter().collect();
        for (port_index, listed_name) in listed.into_iter().enumerate() {
            // A port whose name can't be read has no identity to map.
            let Some(listed_name) = listed_name else {
                continue;
            };
            let input = match new_input() {
                Ok(input) => input,
                Err(error) => {
                    let context = format!("could not open the MIDI port '{listed_name}'");
                    unopened.push((listed_name, error.context(context)));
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
            if let Some(index) = unclaimed.iter().position(|name| **name == port_name) {
                unclaimed.swap_remove(index);
                continue;
            }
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
                    connections.push((port_name, connection));
                }
                // Its kind is its whole message; the rest is the input handed back to retry with,
                // which on Linux (ALSA) can't be shared between threads, as an `Error`'s source
                // must.
                Err(error) => {
                    let error = user_error!("{}", error.kind())
                        .context(format!("could not open the MIDI port '{port_name}'"))
                        .fix("close the other app using it: it is opened again within a second");
                    unopened.push((port_name, error));
                }
            }
        }
        Ok((connections, unopened))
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
