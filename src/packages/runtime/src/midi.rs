// See `58-MIDI Controller.md`
// TODO(MIDI) moves into the `control` package as its first backend, its
// mappings owning their ranges (step 8 of the slots plan); no app calls it
// until then.
use crate::{Origin, ValueKey, ValueStore};
use slots::prelude::*;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use utils::{Error, Result};
use utils::{ResultExt, lock, user_error};
use web_time::Instant;

pub struct MidiEvent {
    /// Device name from `port_name()`, sanitized on Linux (ALSA suffix stripped).
    /// Stable across re-plugging and USB port changes.
    pub device_name: String,
    /// MIDI channel (0-15). Distinguishes layers on the same device.
    pub channel: u8,
    pub kind: MidiEventKind,
}

pub enum MidiEventKind {
    /// Button/PianoKey. `velocity` is normalized to 0.0..1.0 (from 0-127).
    NoteOn { note_id: u8, velocity: f64 },
    /// Button/PianoKey. `velocity` is normalized to 0.0..1.0 (from 0-127).
    NoteOff { note_id: u8, velocity: f64 },
    /// Preset selector button on a controller.
    ProgramChange { program_id: u8 },
    /// Knob/fader. `value` is normalized to 0.0..1.0 (from 0-127).
    ControlChange { control_id: u8, value: f64 },
    /// Pitch wheel. `value` is normalized to 0.0..1.0 (from 14-bit 0-16383).
    PitchBend { value: f64 },
}

/// Identity of a MIDI event, excluding the value.
/// Used as the key in the mapping table.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum MidiEventId {
    NoteOn {
        device_name: String,
        channel: u8,
        note_id: u8,
    },
    NoteOff {
        device_name: String,
        channel: u8,
        note_id: u8,
    },
    ProgramChange {
        device_name: String,
        channel: u8,
        program_id: u8,
    },
    ControlChange {
        device_name: String,
        channel: u8,
        control_id: u8,
    },
    PitchBend {
        device_name: String,
        channel: u8,
    },
}

impl MidiEvent {
    pub fn to_id(&self) -> MidiEventId {
        match &self.kind {
            MidiEventKind::NoteOn { note_id, .. } => MidiEventId::NoteOn {
                device_name: self.device_name.clone(),
                channel: self.channel,
                note_id: *note_id,
            },
            MidiEventKind::NoteOff { note_id, .. } => MidiEventId::NoteOff {
                device_name: self.device_name.clone(),
                channel: self.channel,
                note_id: *note_id,
            },
            MidiEventKind::ProgramChange { program_id } => MidiEventId::ProgramChange {
                device_name: self.device_name.clone(),
                channel: self.channel,
                program_id: *program_id,
            },
            MidiEventKind::ControlChange { control_id, .. } => MidiEventId::ControlChange {
                device_name: self.device_name.clone(),
                channel: self.channel,
                control_id: *control_id,
            },
            MidiEventKind::PitchBend { .. } => MidiEventId::PitchBend {
                device_name: self.device_name.clone(),
                channel: self.channel,
            },
        }
    }

    /// Extract the normalized value (0.0..1.0) from continuous events (CC, Pitch Bend).
    /// Returns None for button events.
    pub fn continuous_value(&self) -> Option<f64> {
        match &self.kind {
            MidiEventKind::ControlChange { value, .. } | MidiEventKind::PitchBend { value } => {
                Some(*value)
            }
            _ => None,
        }
    }
}

/// What happens when we receive a matching event: a write into a value of
/// the simulation's store.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub enum MidiAction {
    /// Writes a fixed value.
    SetValue { key: ValueKey, value: Value },
    /// Continuously map the event's normalized value (0.0..1.0) to the
    /// value's min..max range, which its editing spec gives.
    MapContinuous { key: ValueKey },
}

pub struct MidiManager {
    connections: Vec<midir::MidiInputConnection<()>>,
    event_queue: Arc<Mutex<VecDeque<MidiEvent>>>,
    // TODO(MIDI): support remapping to a different controller
    mappings: HashMap<MidiEventId, MidiAction>,
    last_port_check: Instant,
}

impl MidiManager {
    /// Also the ports that could not be opened: MIDI works with the others.
    pub fn new() -> Result<(Self, Vec<Error>)> {
        let mut manager = Self {
            connections: Vec::new(),
            event_queue: Arc::new(Mutex::new(VecDeque::new())),
            mappings: HashMap::new(),
            last_port_check: Instant::now(),
        };
        let unopened = manager.refresh_ports()?;
        Ok((manager, unopened))
    }

    /// Close all connections and reopen all available ports. Returns the
    /// ports that could not be opened: the others still are.
    pub fn refresh_ports(&mut self) -> Result<Vec<Error>> {
        self.connections.clear();

        // Collect port count first, then connect each with its own MidiInput.
        // connect() consumes the MidiInput, so we need one per port.
        // We enumerate ports on each fresh MidiInput to get a valid port reference.
        let port_count = {
            let midi_input =
                midir::MidiInput::new("coollab").context("could not start MIDI input")?;
            midi_input.ports().len()
        };
        let mut unopened = Vec::new();

        for port_index in 0..port_count {
            let input = midir::MidiInput::new("coollab").context("could not start MIDI input")?;
            let ports = input.ports();
            let Some(port) = ports.get(port_index) else {
                continue; // Port disappeared between enumeration and connect
            };
            let port_name = input
                .port_name(port)
                .unwrap_or_else(|_| "Unknown".to_string());
            let device_name = sanitize_device_name(&port_name);
            let queue = self.event_queue.clone();

            match input.connect(
                port,
                &port_name,
                move |_timestamp, bytes, _| {
                    if let Some(event) = parse_midi_event(bytes, &device_name) {
                        lock(&queue).push_back(event);
                    }
                },
                (),
            ) {
                Ok(connection) => {
                    tracing::debug!("opened the MIDI port '{port_name}'");
                    self.connections.push(connection);
                }
                Err(error) => unopened.push(
                    user_error!("could not open the MIDI port '{port_name}': {error}")
                        .fix("close the other app using it, then reconnect the device"),
                ),
            }
        }

        Ok(unopened)
    }

    /// Internally throttled to once per second, safe to call every frame.
    /// Returns the ports that could not be opened, when it reopened them.
    pub fn refresh_ports_if_changed(&mut self) -> Result<Vec<Error>> {
        if self.last_port_check.elapsed() < std::time::Duration::from_secs(1) {
            return Ok(Vec::new());
        }
        self.last_port_check = Instant::now();

        let available = midir::MidiInput::new("coollab")
            .context("could not start MIDI input")?
            .ports()
            .len();
        if available != self.connections.len() {
            return self.refresh_ports();
        }
        Ok(Vec::new())
    }

    pub fn drain_events(&self) -> Vec<MidiEvent> {
        lock(&self.event_queue).drain(..).collect()
    }

    /// Drain events and write what matching mappings make of them into
    /// `values`, for its next step. Returns any per-event errors (e.g. a
    /// fader mapped to an unsupported value type) for the caller to surface;
    /// one failing event doesn't stop the rest.
    pub fn drain_and_apply_events(&self, values: &mut ValueStore) -> Vec<Error> {
        self.apply_events(&self.drain_events(), values)
    }

    /// Apply a batch of events against the current mappings. Returns any per-event
    /// errors; one failing event doesn't stop the rest.
    pub fn apply_events(&self, events: &[MidiEvent], values: &mut ValueStore) -> Vec<Error> {
        let mut errors = Vec::new();
        for event in events {
            let event_id = event.to_id();
            if let Some(action) = self.mappings.get(&event_id)
                && let Err(error) = apply_action(action, event, values)
            {
                errors.push(error);
            }
        }
        errors
    }

    pub fn add_mapping(&mut self, id: MidiEventId, action: MidiAction) {
        self.mappings.insert(id, action);
    }

    pub fn remove_mapping(&mut self, id: &MidiEventId) {
        self.mappings.remove(id);
    }

    pub fn mappings(&self) -> &HashMap<MidiEventId, MidiAction> {
        &self.mappings
    }

    /// Replace all mappings. See `64-Project Save-Load.md`.
    pub fn set_mappings(&mut self, mappings: HashMap<MidiEventId, MidiAction>) {
        self.mappings = mappings;
    }

    pub fn has_mapping_for_value(&self, key: &ValueKey) -> bool {
        self.mappings.values().any(|action| match action {
            MidiAction::SetValue { key: mapped, .. }
            | MidiAction::MapContinuous { key: mapped } => mapped == key,
        })
    }

    pub fn value_for_event(&self, event_id: &MidiEventId) -> Option<&ValueKey> {
        self.mappings.get(event_id).map(|action| match action {
            MidiAction::SetValue { key, .. } | MidiAction::MapContinuous { key } => key,
        })
    }

    pub fn port_count(&self) -> usize {
        self.connections.len()
    }
}

/// Writes what `action` makes of `event` into `values`. A mapping onto a
/// value no compiled read declares does nothing.
// TODO(MIDI) such a mapping is broken (its UiNode deleted, its input wired):
// a state to show, not a silent no-op (the slots plan's section H).
fn apply_action(action: &MidiAction, event: &MidiEvent, values: &mut ValueStore) -> Result<()> {
    match action {
        MidiAction::SetValue { key, value } => {
            if values.declaration(key).is_none() {
                return Ok(());
            }
            values.set(key.clone(), value.clone(), Origin::Midi)
        }
        MidiAction::MapContinuous { key } => {
            let Some(normalized_value) = event.continuous_value() else {
                return Ok(());
            };
            let (Some(declaration), Some(current)) = (values.declaration(key), values.value(key))
            else {
                return Ok(());
            };
            let mut value = declaration.editing_spec.with_default_value();
            value.set_value(current)?;
            apply_continuous_value(normalized_value, &mut value)?;
            values.set(key.clone(), value.to_value(), Origin::Midi)
        }
    }
}

/// Interpolate a normalized value (0.0..1.0) into the value's min..max range.
/// Errors for value types a 0..1 fader can't drive (Vec2, Color, ...) so the
/// caller can surface the bad mapping.
pub fn apply_continuous_value(normalized_value: f64, value: &mut ValueWithMetadata) -> Result<()> {
    match value {
        ValueWithMetadata::Number(value, meta) => {
            let min = meta.min_or_fallback();
            let max = meta.max_or_fallback();
            value.0 = min + normalized_value * (max - min);
        }
        ValueWithMetadata::Integer(value, meta) => {
            let min = meta.min_or_fallback();
            let max = meta.max_or_fallback();
            value.0 = utils::lerp_int(normalized_value, min, max).clamp(min, max);
        }
        ValueWithMetadata::Normalized(value, meta) => {
            value.0 = lerp_in(normalized_value, meta.min, meta.max, (0.0, 1.0));
        }
        ValueWithMetadata::SignedNormalized(value, meta) => {
            value.0 = lerp_in(normalized_value, meta.min, meta.max, (-1.0, 1.0));
        }
        ValueWithMetadata::Angle(value, meta) => {
            value.0 = lerp_in(normalized_value, meta.min, meta.max, (0.0, 1.0));
        }
        ValueWithMetadata::Phase(value, meta) => {
            value.0 = lerp_in(normalized_value, meta.min, meta.max, (0.0, 1.0));
        }
        ValueWithMetadata::Length(value, meta) => {
            value.0 = lerp_in(normalized_value, meta.min, meta.max, (0.0, 1.0));
        }
        ValueWithMetadata::Rotation2D(value, meta) => {
            value.0 = lerp_in(normalized_value, meta.min, meta.max, (0.0, 1.0));
        }
        ValueWithMetadata::Frequency(value, meta) => {
            value.0 = lerp_in(normalized_value, meta.min, meta.max, (0.0, 1.0));
        }
        ValueWithMetadata::Depth(value, meta) => {
            value.0 = lerp_in(normalized_value, meta.min, meta.max, (0.0, 1.0));
        }
        ValueWithMetadata::RelativeDepth(value, meta) => {
            value.0 = lerp_in(normalized_value, meta.min, meta.max, (0.0, 1.0));
        }
        ValueWithMetadata::Bool(value, _) => {
            value.0 = normalized_value >= 0.5;
        }
        ValueWithMetadata::Enum(value, meta) => {
            if !meta.options.is_empty() {
                let last = meta.options.len() as i64 - 1;
                let index = utils::lerp_int(normalized_value, 0, last).clamp(0, last) as usize;
                *value = EnumValue::from_index(index, &meta.options)?;
            }
        }
        ValueWithMetadata::Event(value, _) => {
            value.trigger_on_next_frame();
        }
        ValueWithMetadata::Vector2(_, _)
        | ValueWithMetadata::Vector3(_, _)
        | ValueWithMetadata::Vector4(_, _)
        | ValueWithMetadata::IntVector2(_, _)
        | ValueWithMetadata::IntVector3(_, _)
        | ValueWithMetadata::IntVector4(_, _)
        | ValueWithMetadata::Matrix3(_, _)
        | ValueWithMetadata::Matrix4(_, _)
        | ValueWithMetadata::Color(_, _)
        | ValueWithMetadata::SdrColor(_, _)
        | ValueWithMetadata::Position2D(_, _)
        | ValueWithMetadata::Displacement2D(_, _)
        | ValueWithMetadata::Direction2D(_, _)
        | ValueWithMetadata::Size2D(_, _)
        | ValueWithMetadata::Position3D(_, _)
        | ValueWithMetadata::Direction3D(_, _)
        | ValueWithMetadata::TimePoint(_, _)
        | ValueWithMetadata::Duration(_, _)
        | ValueWithMetadata::Date(_, _)
        | ValueWithMetadata::Text(_, _)
        | ValueWithMetadata::Path(_, _)
        | ValueWithMetadata::ImageEncoding(_, _)
        | ValueWithMetadata::ImageSize(_, _)
        | ValueWithMetadata::RichText(_, _) => {
            return Err(user_error!(
                "a MIDI fader cannot drive a {} value",
                value.value().variant_name()
            )
            .fix("map the fader to a single number, a Bool, an Enum or an Event instead"));
        }
    }
    Ok(())
}

/// `normalized_value` mapped into `min`..`max`, or into `fallback` for an
/// open end.
fn lerp_in(normalized_value: f64, min: Option<f64>, max: Option<f64>, fallback: (f64, f64)) -> f64 {
    let (min, max) = (min.unwrap_or(fallback.0), max.unwrap_or(fallback.1));
    min + normalized_value * (max - min)
}

/// Parse raw MIDI bytes into a MidiEvent
fn parse_midi_event(bytes: &[u8], device_name: &str) -> Option<MidiEvent> {
    let message = wmidi::MidiMessage::try_from(bytes).ok()?;
    let (channel, kind) = match message {
        wmidi::MidiMessage::NoteOn(channel, note, velocity) => {
            // Velocity 0 is treated as NoteOff per MIDI spec.
            let note_id = u8::from(note);
            let velocity = u8::from(velocity) as f64 / 127.0;
            if velocity == 0.0 {
                (
                    channel.index(),
                    MidiEventKind::NoteOff { note_id, velocity },
                )
            } else {
                (channel.index(), MidiEventKind::NoteOn { note_id, velocity })
            }
        }
        wmidi::MidiMessage::NoteOff(channel, note, velocity) => (
            channel.index(),
            MidiEventKind::NoteOff {
                note_id: u8::from(note),
                velocity: u8::from(velocity) as f64 / 127.0,
            },
        ),
        wmidi::MidiMessage::ProgramChange(channel, program) => (
            channel.index(),
            MidiEventKind::ProgramChange {
                program_id: u8::from(program),
            },
        ),
        wmidi::MidiMessage::ControlChange(channel, control, value) => (
            channel.index(),
            MidiEventKind::ControlChange {
                control_id: u8::from(control),
                value: u8::from(value) as f64 / 127.0,
            },
        ),
        wmidi::MidiMessage::PitchBendChange(channel, pitch_bend) => {
            let raw: u16 = pitch_bend.into();
            (
                channel.index(),
                MidiEventKind::PitchBend {
                    value: raw as f64 / 16383.0,
                },
            )
        }
        _ => return None,
    };

    Some(MidiEvent {
        device_name: device_name.to_string(),
        channel,
        kind,
    })
}

/// Strip the ALSA client:port suffix on Linux (e.g. " 20:0" from "Device:Port 20:0").
/// On other platforms this is a no-op.
/// This is important to make sure the device name is always the same when we plug/unplug on a different port. Since the user would expect it to still be recognized as the same device
fn sanitize_device_name(port_name: &str) -> String {
    #[cfg(target_os = "linux")]
    {
        // ALSA format: "ClientName:PortName client_id:port_id"
        // Strip the trailing " digits:digits"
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
