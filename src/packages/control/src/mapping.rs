use crate::Control;
use serde::{Deserialize, Serialize};
use slots::prelude::*;
use slots::{Domain, EditingSpec, Step, ValueRange, ValueType};
use utils::{Result, user_error};

/// What a control does to the value it is mapped onto. The value itself, its
/// target, is the host's to name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mapping {
    pub control: Control,
    pub action: Action,
    /// The ValueType it was learned for: onto a value of another, the
    /// mapping is broken.
    pub learned_for: ValueType,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Action {
    /// A position of the control sets the value at that place of `range`.
    Continuous { range: MappedRange, takeover: Takeover },
    /// A press, and a release, do something; a continuous control presses
    /// when it goes past its middle.
    Button(ButtonAction),
}

/// The values a control's travel spans: the mapping's own, copied from the
/// input's when it is learned, so editing the input's range later never
/// moves it (`58-MIDI Controller.md`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum MappedRange {
    /// For a number or an integer: from `range.min` at one end to `range.max`
    /// at the other, on `step` if it has one, an integer rounded.
    Numbers {
        range: ValueRange,
        step: Option<Step>,
    },
    /// For an Enum: its options spread along the travel, in order.
    Options(Vec<EnumOption>),
    /// For a Bool: false on the first half, true on the second.
    Bool,
}

/// What an absolute control does when its position and the value disagree,
/// after the value was set otherwise (a mouse edit, another control).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Takeover {
    /// Nothing, until the control passes the value; then it follows. A
    /// control not yet moved has not caught it.
    Pickup,
    /// The value goes to the control's position at once.
    Jump,
    /// The value follows the control's moves, scaled so both meet at the end
    /// of its travel.
    ValueScaling,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum ButtonAction {
    /// Triggers an Event on each press.
    Trigger,
    /// Flips a Bool on each press.
    Toggle,
    /// A Bool true while pressed, false once released.
    Hold,
    /// Sets this value on each press.
    Set(Value),
    /// Selects the next of these options on each press, the first after the
    /// last.
    NextOption(Vec<EnumOption>),
}

/// How a value of a ValueType can be driven, if it can.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MappableKind {
    /// A value made of one float: a Number, an Angle, a Percentage, ...
    Scalar,
    Integer,
    Bool,
    Enum,
    Event,
}

impl MappableKind {
    /// `None` for a ValueType no single control can drive yet: a vector or a
    /// colour, whose components would each need one, or a text.
    // TODO(MIDI) components of vectors and colours, once 2D controls exist.
    pub fn of(value_type: ValueType) -> Option<Self> {
        Some(match value_type {
            ValueType::Number
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Angle
            | ValueType::Length
            | ValueType::SignedDistance
            | ValueType::Rotation2D
            | ValueType::Frequency
            | ValueType::Depth
            | ValueType::RelativeDepth => MappableKind::Scalar,
            ValueType::Integer | ValueType::Index => MappableKind::Integer,
            ValueType::Bool => MappableKind::Bool,
            ValueType::Enum => MappableKind::Enum,
            ValueType::Event => MappableKind::Event,
            ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::Color
            | ValueType::Radiance
            | ValueType::Position2D
            | ValueType::Position3D
            | ValueType::Displacement2D
            | ValueType::Displacement3D
            | ValueType::Direction2D
            | ValueType::Direction3D
            | ValueType::Rotation3D
            | ValueType::Size2D
            | ValueType::ImageSize
            | ValueType::ImageStorage
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Date
            | ValueType::Vector2
            | ValueType::Vector3
            | ValueType::Vector4
            | ValueType::IntVector2
            | ValueType::IntVector3
            | ValueType::IntVector4
            | ValueType::Matrix3
            | ValueType::Matrix4 => return None,
        })
    }
}

impl Mapping {
    /// `control` mapped onto a value now `current`, edited as `editing` says
    /// within `domain`: a continuous control spans the value's soft range and
    /// picks it up; a button triggers an Event, toggles a Bool, steps an Enum
    /// and recalls `current` for anything else. Errs on a value no control can
    /// drive.
    pub fn learned(
        control: Control,
        current: &Value,
        editing: &EditingSpec,
        domain: Option<&Domain>,
    ) -> Result<Self> {
        let value_type = current.value_type();
        let kind = MappableKind::of(value_type).ok_or_else(|| {
            user_error!("a controller cannot drive a {} value", value_type.label())
                .fix("map a single number, an integer, a Bool, an Enum or an Event instead")
        })?;
        let options = || -> Result<Vec<EnumOption>> {
            match editing.options() {
                [] => Err(user_error!("this Enum has no options to map onto")),
                options => Ok(options.to_vec()),
            }
        };
        let action = match (kind, control.kind.is_continuous()) {
            (MappableKind::Event, _) => Action::Button(ButtonAction::Trigger),
            (MappableKind::Bool, false) => Action::Button(ButtonAction::Toggle),
            (MappableKind::Enum, false) => Action::Button(ButtonAction::NextOption(options()?)),
            (MappableKind::Scalar | MappableKind::Integer, false) => {
                Action::Button(ButtonAction::Set(current.clone()))
            }
            (MappableKind::Bool, true) => Action::Continuous {
                range: MappedRange::Bool,
                takeover: Takeover::Pickup,
            },
            (MappableKind::Enum, true) => Action::Continuous {
                range: MappedRange::Options(options()?),
                takeover: Takeover::Pickup,
            },
            (MappableKind::Scalar | MappableKind::Integer, true) => Action::Continuous {
                range: MappedRange::Numbers {
                    range: numbers_range(editing, domain, value_type),
                    step: editing.step,
                },
                takeover: Takeover::Pickup,
            },
        };
        Ok(Self {
            control,
            action,
            learned_for: value_type,
        })
    }

    /// Why it can no longer drive a value of `value_type`, if it can't.
    pub fn verify_drives(&self, value_type: ValueType) -> Result<()> {
        if MappableKind::of(value_type).is_none() {
            return Err(user_error!("a {} value cannot be driven by a controller", value_type.label()));
        }
        if value_type != self.learned_for {
            return Err(user_error!(
                "it was learned for a {} value, the input is now a {}",
                self.learned_for.label(),
                value_type.label()
            )
            .fix("map the control again"));
        }
        Ok(())
    }

    /// Why `action` cannot drive the value it was learned for, if it can't: a range of options
    /// for a number, a toggle for an Enum, a value of another ValueType to set...
    pub fn verify_action(&self, action: &Action) -> Result<()> {
        let value_type = self.learned_for;
        let kind = MappableKind::of(value_type).ok_or_else(|| {
            user_error!("a {} value cannot be driven by a controller", value_type.label())
        })?;
        let suits = match (action, kind) {
            (Action::Continuous { .. }, MappableKind::Event) => false,
            (Action::Continuous { range, .. }, _) => matches!(
                (range, kind),
                (MappedRange::Numbers { .. }, MappableKind::Scalar | MappableKind::Integer)
                    | (MappedRange::Options(_), MappableKind::Enum)
                    | (MappedRange::Bool, MappableKind::Bool)
            ),
            (Action::Button(ButtonAction::Trigger), kind) => kind == MappableKind::Event,
            (Action::Button(ButtonAction::Toggle | ButtonAction::Hold), kind) => {
                kind == MappableKind::Bool
            }
            (Action::Button(ButtonAction::Set(value)), kind) => {
                kind != MappableKind::Event && value.value_type() == value_type
            }
            (Action::Button(ButtonAction::NextOption(_)), kind) => kind == MappableKind::Enum,
        };
        let empty_options = match action {
            Action::Continuous {
                range: MappedRange::Options(options),
                ..
            }
            | Action::Button(ButtonAction::NextOption(options)) => options.is_empty(),
            Action::Continuous { .. } | Action::Button(_) => false,
        };
        if !suits {
            return Err(user_error!("this action cannot drive a {} value", value_type.label()));
        }
        if empty_options {
            return Err(user_error!("an action stepping through no option drives nothing"));
        }
        Ok(())
    }
}

/// Where a control of a number or an integer spans: its soft range, its
/// ValueType's or its domain's ends, else a span suiting its ValueType.
fn numbers_range(editing: &EditingSpec, domain: Option<&Domain>, value_type: ValueType) -> ValueRange {
    let domain = domain.cloned().or_else(|| Domain::of_value_type(&value_type));
    editing
        .display_range(domain.as_ref(), value_type)
        .both_ends()
        .unwrap_or(if value_type.is_integer() {
            ValueRange::new(0.0, 10.0)
        } else {
            ValueRange::new(0.0, 1.0)
        })
}
