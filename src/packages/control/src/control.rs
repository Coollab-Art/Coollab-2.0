use serde::{Deserialize, Serialize};
use std::fmt;

/// A device as the user knows it: its port's name, which survives replugging
/// it into another port. Two identical controllers share one.
// TODO(MIDI) two identical controllers share their mappings: midir gives no identity that survives
// replugging.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct DeviceName(pub String);

/// One knob, fader, key or button of a device.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Control {
    pub device: DeviceName,
    /// A MIDI channel (0-15), which tells apart the layers of one device.
    pub channel: u8,
    pub kind: ControlKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ControlKind {
    /// A MIDI knob or fader, by its controller number.
    ControlChange(u8),
    /// A MIDI key or pad: pressed while its note is on.
    Note(u8),
    PitchBend,
    /// A MIDI preset button: pressed, never released.
    ProgramChange(u8),
    /// One of the virtual controller's sliders.
    Slider(u8),
    /// One of the virtual controller's buttons.
    Button(u8),
}

/// What a control did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// An absolute control moved to this position, in [0, 1].
    Position(f64),
    /// A MIDI control change's value, its 7 bits as the device sent them: a knob's position or
    /// an endless encoder's step, as its mapping's [`crate::Reading`] says.
    ControlChange(u8),
    Press,
    Release,
    /// An endless encoder turned by this many detents, negative for the other
    /// way: a control change read as relative.
    Step(i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ControlEvent {
    pub control: Control,
    pub motion: Motion,
}

impl ControlKind {
    /// Whether it has a position, rather than being pressed and released.
    pub fn is_continuous(self) -> bool {
        match self {
            ControlKind::ControlChange(_) | ControlKind::PitchBend | ControlKind::Slider(_) => true,
            ControlKind::Note(_) | ControlKind::ProgramChange(_) | ControlKind::Button(_) => false,
        }
    }
}

impl fmt::Display for ControlKind {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        match self {
            ControlKind::ControlChange(number) => write!(formatter, "CC {number}"),
            ControlKind::Note(number) => write!(formatter, "Note {number}"),
            ControlKind::PitchBend => write!(formatter, "Pitch bend"),
            ControlKind::ProgramChange(number) => write!(formatter, "Program {number}"),
            ControlKind::Slider(index) => write!(formatter, "Slider {}", u16::from(*index) + 1),
            ControlKind::Button(index) => write!(formatter, "Button {}", u16::from(*index) + 1),
        }
    }
}

/// `CC 14, nanoKONTROL2`, the channel named only past the first.
impl fmt::Display for Control {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(formatter, "{}", self.kind)?;
        if self.channel != 0 {
            write!(formatter, " (channel {})", u16::from(self.channel) + 1)?;
        }
        write!(formatter, ", {}", self.device.0)
    }
}

impl fmt::Display for DeviceName {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}
