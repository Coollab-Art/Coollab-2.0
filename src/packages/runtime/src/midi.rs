// See `58-MIDI Controller.md`
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use utils::{Error, Result};
use values::prelude::*;
use variables::prelude::*;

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

/// What happens when we receive a matching event.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub enum MidiAction {
    /// Set variable to a fixed value
    SetValue {
        variable_id: VariableId,
        value: Value,
    },
    /// Continuously map the event's normalized value (0.0..1.0) to variable's min..max range.
    MapContinuous { variable_id: VariableId },
}

pub struct MidiManager {
    connections: Vec<midir::MidiInputConnection<()>>,
    event_queue: Arc<Mutex<VecDeque<MidiEvent>>>,
    // TODO(MIDI): support remapping to a different controller
    mappings: HashMap<MidiEventId, MidiAction>,
    last_port_check: Instant,
}

impl MidiManager {
    pub fn new() -> utils::Result<Self> {
        let mut manager = Self {
            connections: Vec::new(),
            event_queue: Arc::new(Mutex::new(VecDeque::new())),
            mappings: HashMap::new(),
            last_port_check: Instant::now(),
        };
        if let Err(error) = manager.refresh_ports() {
            tracing::warn!("Failed to open some MIDI ports: {error}");
        }
        Ok(manager)
    }

    /// Close all connections and reopen all available ports.
    pub fn refresh_ports(&mut self) -> utils::Result<()> {
        self.connections.clear();

        // Collect port count first, then connect each with its own MidiInput.
        // connect() consumes the MidiInput, so we need one per port.
        // We enumerate ports on each fresh MidiInput to get a valid port reference.
        let port_count = {
            let midi_input =
                midir::MidiInput::new("coollab").map_err(|error| format!("MIDI init: {error}"))?;
            midi_input.ports().len()
        };

        for port_index in 0..port_count {
            let input =
                midir::MidiInput::new("coollab").map_err(|error| format!("MIDI init: {error}"))?;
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
                    if let Some(event) = parse_midi_event(bytes, &device_name)
                        && let Ok(mut queue) = queue.lock()
                    {
                        queue.push_back(event);
                    }
                },
                (),
            ) {
                Ok(connection) => {
                    tracing::info!("Opened MIDI port: {port_name}"); // TODO(MIDI) log error properly
                    self.connections.push(connection);
                }
                Err(error) => {
                    tracing::warn!("Failed to open MIDI port '{port_name}': {error}"); // TODO(MIDI) log error properly
                }
            }
        }

        Ok(())
    }

    /// Internally throttled to once per second, safe to call every frame.
    pub fn refresh_ports_if_changed(&mut self) -> utils::Result<()> {
        if self.last_port_check.elapsed() < std::time::Duration::from_secs(1) {
            return Ok(());
        }
        self.last_port_check = Instant::now();

        let available = midir::MidiInput::new("coollab")
            .map(|input| input.ports().len())
            .unwrap_or(0);
        if available != self.connections.len() {
            self.refresh_ports()?;
        }
        Ok(())
    }

    pub fn drain_events(&self) -> Vec<MidiEvent> {
        let Ok(mut queue) = self.event_queue.lock() else {
            return Vec::new();
        };
        queue.drain(..).collect()
    }

    /// Drain events and apply matching mappings to the blackboard. Returns any
    /// per-event errors (e.g. a fader mapped to an unsupported variable type) for
    /// the caller to surface; one failing event doesn't stop the rest.
    pub fn process_events(&self, blackboard: &mut dyn VariableStore) -> Vec<Error> {
        self.apply_events(&self.drain_events(), blackboard)
    }

    /// Apply a batch of events against the current mappings. Returns any per-event
    /// errors; one failing event doesn't stop the rest.
    pub fn apply_events(
        &self,
        events: &[MidiEvent],
        blackboard: &mut dyn VariableStore,
    ) -> Vec<Error> {
        let mut errors = Vec::new();
        for event in events {
            let event_id = event.to_id();
            if let Some(action) = self.mappings.get(&event_id)
                && let Err(error) = apply_action(action, event, blackboard)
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

    pub fn has_mapping_for_variable(&self, variable_id: &VariableId) -> bool {
        self.mappings.values().any(|action| match action {
            MidiAction::SetValue {
                variable_id: id, ..
            }
            | MidiAction::MapContinuous { variable_id: id } => *id == *variable_id,
        })
    }

    pub fn variable_for_event(&self, event_id: &MidiEventId) -> Option<&VariableId> {
        self.mappings.get(event_id).map(|action| match action {
            MidiAction::SetValue { variable_id, .. }
            | MidiAction::MapContinuous { variable_id } => variable_id,
        })
    }

    pub fn port_count(&self) -> usize {
        self.connections.len()
    }
}

fn apply_action(
    action: &MidiAction,
    event: &MidiEvent,
    blackboard: &mut dyn VariableStore,
) -> Result<()> {
    match action {
        MidiAction::SetValue { variable_id, value } => {
            if let Some(named_variable) = blackboard.get_mut(variable_id) {
                named_variable.value.set_value(value);
            }
            Ok(())
        }
        MidiAction::MapContinuous { variable_id } => {
            let Some(normalized_value) = event.continuous_value() else {
                return Ok(());
            };
            let Some(named_variable) = blackboard.get_mut(variable_id) else {
                return Ok(());
            };
            apply_continuous_value(normalized_value, &mut named_variable.value)
        }
    }
}

/// Interpolate a normalized value (0.0..1.0) into the variable's min..max range.
/// Errors for variable types a 0..1 fader can't drive (Vec2, Color, ...) so the
/// caller can surface the bad mapping.
pub fn apply_continuous_value(normalized_value: f64, value: &mut ValueWithMetadata) -> Result<()> {
    match value {
        ValueWithMetadata::Float(value, meta) => {
            let min = meta.min_or_fallback() as f64;
            let max = meta.max_or_fallback() as f64;
            value.0 = (min + normalized_value * (max - min)) as f32;
        }
        ValueWithMetadata::Int(value, meta) => {
            let min = meta.min_or_fallback() as i64;
            let max = meta.max_or_fallback() as i64;
            value.0 = utils::lerp_int(normalized_value, min, max).clamp(min, max) as i32;
        }
        ValueWithMetadata::Uint(value, meta) => {
            let min = meta.min_or_fallback() as i64;
            let max = meta.max_or_fallback() as i64;
            value.0 = utils::lerp_int(normalized_value, min, max).clamp(min, max) as u32;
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
        ValueWithMetadata::Vec2(_, _)
        | ValueWithMetadata::Vec3(_, _)
        | ValueWithMetadata::Vec4(_, _)
        | ValueWithMetadata::IVec2(_, _)
        | ValueWithMetadata::IVec3(_, _)
        | ValueWithMetadata::IVec4(_, _)
        | ValueWithMetadata::UVec2(_, _)
        | ValueWithMetadata::UVec3(_, _)
        | ValueWithMetadata::UVec4(_, _)
        | ValueWithMetadata::Mat3(_, _)
        | ValueWithMetadata::Mat4(_, _)
        | ValueWithMetadata::Color(_, _)
        | ValueWithMetadata::Date(_, _)
        | ValueWithMetadata::Time(_, _)
        | ValueWithMetadata::FrameIndex(_, _)
        | ValueWithMetadata::String(_, _)
        | ValueWithMetadata::Path(_, _)
        | ValueWithMetadata::ImageSize(_, _) => {
            return Err("continuous MIDI mapping (a 0..1 fader) only supports Float, Int, Uint, Bool, Enum and Event variables".into());
        }
    }
    Ok(())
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
