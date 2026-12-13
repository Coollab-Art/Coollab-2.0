use crate::{Control, Reading};
use serde::{Deserialize, Serialize};
use slots::prelude::*;
use slots::{EditingSpec, Scale, SoftRange, ValueRange, ValueType};
use utils::{Result, user_error};

/// What a control does to the value it is mapped onto. The value itself, its
/// target, is the host's to name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mapping {
    pub control: Control,
    /// How its control's control changes are read: as positions or as an encoder's steps. Apart
    /// from the action, as a property of the control's messages, so a host storing each field
    /// on its own revises it without touching what the user set of the action.
    pub reading: Reading,
    pub action: Action,
    /// The ValueType it was learned for: onto a value of another, the
    /// mapping is broken.
    pub learned_for: ValueType,
}

/// A value a control can be learned onto, as its host resolves it.
#[derive(Clone, Debug, PartialEq)]
pub struct MappableValue {
    /// The ValueType the mapping is learned for.
    pub value_type: ValueType,
    /// Its soft range and scale, which a mapping learned onto it copies.
    pub editing: EditingSpec,
    /// What a continuous control learned onto it spans (`InputSlot::display_range`).
    pub display_range: SoftRange,
    pub current: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Action {
    /// A position of the control sets the value at that place of `range`; a step moves it
    /// along `range`, whatever the takeover.
    Continuous {
        range: MappedRange,
        takeover: Takeover,
    },
    /// A press, and a release, do something; a continuous control presses
    /// when it goes past its middle.
    Button(ButtonAction),
}

/// The values a control's travel spans: the mapping's own, copied from the
/// input's when it is learned, so editing the input's range later never
/// moves it (`355-Controller Mappings.md`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum MappedRange {
    /// For a number or an integer: from `range.min` at one end to `range.max`
    /// at the other along `scale`, on `step` if it has one, an integer rounded.
    Numbers {
        range: ValueRange,
        step: Option<slots::Step>,
        scale: RangeScale,
    },
    /// For an Enum: its options spread along the travel, in order.
    Options(Vec<EnumOption>),
    /// For a Bool: false on the first half, true on the second.
    Bool,
}

/// How a control's travel spreads over a [`MappedRange::Numbers`].
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    strum::EnumIter,
)]
pub enum RangeScale {
    Linear,
    /// Each part of the travel multiplies the value by as much: half way along 1 to 100 is 10.
    /// Only for a range of one sign, neither end at 0.
    Logarithmic,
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
            ValueType::Integer | ValueType::Index => MappableKind::Integer,
            ValueType::Bool => MappableKind::Bool,
            ValueType::Enum => MappableKind::Enum,
            ValueType::Event => MappableKind::Event,
            // Made of one float, as evaluating it reads it (`Value::scalar_mut`).
            value_type => {
                Value::default_of_value_type(value_type)?.scalar()?;
                MappableKind::Scalar
            }
        })
    }

    /// Whether `action` can drive a value of this kind: the one table both learning and
    /// editing a mapping follow.
    fn is_driven_by(self, action: &Action) -> bool {
        match action {
            Action::Continuous { range, .. } => matches!(
                (range, self),
                (
                    MappedRange::Numbers { .. },
                    MappableKind::Scalar | MappableKind::Integer
                ) | (MappedRange::Options(_), MappableKind::Enum)
                    | (MappedRange::Bool, MappableKind::Bool)
            ),
            Action::Button(ButtonAction::Trigger) => self == MappableKind::Event,
            Action::Button(ButtonAction::Toggle | ButtonAction::Hold) => self == MappableKind::Bool,
            Action::Button(ButtonAction::Set(_)) => self != MappableKind::Event,
            Action::Button(ButtonAction::NextOption(_)) => self == MappableKind::Enum,
        }
    }
}

impl Mapping {
    /// `control` mapped onto `value`: a continuous control spans its `display_range` on its
    /// editing's scale, reads its control changes as `reading` says ([`crate::Router::route`]
    /// detects it while learning) and picks the value up; a button triggers an Event, toggles a
    /// Bool, steps an Enum and recalls the value now for anything else. Errs on a value no control
    /// can drive.
    pub fn learned(control: Control, reading: Reading, value: &MappableValue) -> Result<Self> {
        let MappableValue {
            value_type,
            editing,
            display_range,
            current,
        } = value;
        let value_type = *value_type;
        let kind = MappableKind::of(value_type).ok_or_else(|| {
            user_error!("a controller cannot drive a {} value", value_type.label())
                .fix("map a single number, an integer, a Bool, an Enum or an Event instead")
        })?;
        let options = || -> Result<Vec<EnumOption>> {
            match editing.options() {
                [] => Err(user_error!("this Enum has no options to map onto")
                    .fix("give the Enum options, or map another value")),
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
            (MappableKind::Scalar | MappableKind::Integer, true) => {
                // A span suiting the ValueType where the input's leaves an end open.
                let range = display_range
                    .both_ends()
                    .unwrap_or(if value_type.is_integer() {
                        ValueRange::new(0.0, 10.0)
                    } else {
                        ValueRange::new(0.0, 1.0)
                    });
                let (range, scale) = match editing.scale {
                    Scale::Logarithmic { .. } => logarithmic_span(range),
                    Scale::Linear { .. } => (range, RangeScale::Linear),
                };
                Action::Continuous {
                    range: MappedRange::Numbers {
                        range,
                        step: editing.step,
                        scale,
                    },
                    takeover: Takeover::Pickup,
                }
            }
        };
        Ok(Self {
            control,
            reading,
            action,
            learned_for: value_type,
        })
    }

    /// Why it can no longer drive a value of `value_type`, if it can't.
    pub fn verify_drives(&self, value_type: ValueType) -> Result<()> {
        if MappableKind::of(value_type).is_none() {
            return Err(user_error!(
                "a {} value cannot be driven by a controller",
                value_type.label()
            )
            .fix("remove the mapping"));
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
        let label = value_type.label();
        let kind = MappableKind::of(value_type).ok_or_else(|| {
            user_error!("a {label} value cannot be driven by a controller")
                .fix("remove the mapping")
        })?;
        if !kind.is_driven_by(action) {
            return Err(user_error!("this action cannot drive a {label} value")
                .fix(format!("pick an action suiting a {label} value")));
        }
        match action {
            Action::Button(ButtonAction::Set(value)) if value.value_type() != value_type => {
                Err(user_error!(
                    "it sets a {} value onto a {label} one",
                    value.value_type().label()
                )
                .fix(format!("set a {label} value")))
            }
            Action::Continuous {
                range: MappedRange::Options(options),
                ..
            }
            | Action::Button(ButtonAction::NextOption(options))
                if options.is_empty() =>
            {
                Err(
                    user_error!("an action stepping through no option drives nothing")
                        .fix("give it at least one option"),
                )
            }
            Action::Continuous {
                range: MappedRange::Numbers { range, scale, .. },
                ..
            } => scale.verify_spans(*range),
            Action::Continuous { .. } | Action::Button(_) => Ok(()),
        }
    }
}

/// How far from 0 a logarithmic range learned from one ending at 0 starts, as a part of its
/// other end: three decades, as much travel as a drag's logarithmic scale gives a value.
const LOGARITHMIC_START_FROM_0: f64 = 1.0 / 1000.0;

/// `range` spanned logarithmically: an end at 0, as a Length's range starts, moved off it to
/// [`LOGARITHMIC_START_FROM_0`] of the other end. A range crossing 0 is spanned linearly
/// instead, since either side alone would drop the values of the other.
fn logarithmic_span(range: ValueRange) -> (ValueRange, RangeScale) {
    let (min, max) = (range.min.0, range.max.0);
    let range = match (min == 0.0, max == 0.0) {
        (true, false) => ValueRange::new(max * LOGARITHMIC_START_FROM_0, max),
        (false, true) => ValueRange::new(min, min * LOGARITHMIC_START_FROM_0),
        (true, true) | (false, false) => range,
    };
    match RangeScale::Logarithmic.verify_spans(range) {
        Ok(()) => (range, RangeScale::Logarithmic),
        Err(_) => (range, RangeScale::Linear),
    }
}

impl RangeScale {
    /// Why it can't spread a control's travel over `range`, if it can't: a logarithmic scale
    /// never reaches 0, nor crosses it.
    pub fn verify_spans(self, range: ValueRange) -> Result<()> {
        match self {
            RangeScale::Linear => Ok(()),
            RangeScale::Logarithmic => {
                let (min, max) = (range.min.0, range.max.0);
                if min * max > 0.0 && min.is_finite() && max.is_finite() {
                    Ok(())
                } else {
                    Err(user_error!(
                        "a logarithmic scale cannot span from {min} to {max}, which reaches 0"
                    )
                    .fix("give the range two ends of one sign, neither at 0, or a linear scale"))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ControlKind, DeviceName};

    /// Whatever learning makes, editing the mapping accepts: the two read one table.
    #[test]
    fn every_learned_action_suits_its_value() {
        let options: Vec<EnumOption> = (0..2)
            .map(|index| EnumOption {
                as_int: index,
                as_string: format!("option {index}"),
                shown_as: None,
            })
            .collect();
        let values = [
            Value::Number(NumberValue(0.5)),
            Value::Angle(AngleValue(0.5)),
            Value::Integer(IntegerValue(3)),
            Value::Bool(BoolValue(true)),
            Value::Enum(EnumValue::from_index(0, &options).unwrap()),
            Value::Event(EventValue::default()),
        ];
        for kind in [ControlKind::ControlChange(1), ControlKind::Note(1)] {
            let control = Control {
                device: DeviceName("device".into()),
                channel: 0,
                kind,
            };
            for value in &values {
                let mapping = Mapping::learned(
                    control.clone(),
                    Reading::unheard(kind),
                    &MappableValue {
                        value_type: value.value_type(),
                        editing: EditingSpec::of_options(options.clone()),
                        display_range: SoftRange::default(),
                        current: value.clone(),
                    },
                )
                .unwrap();
                mapping.verify_action(&mapping.action).unwrap();
            }
        }
    }

    #[test]
    fn a_vector_cannot_be_mapped() {
        assert!(MappableKind::of(ValueType::Vector2).is_none());
        assert!(MappableKind::of(ValueType::Color).is_none());
        assert_eq!(
            MappableKind::of(ValueType::Angle),
            Some(MappableKind::Scalar)
        );
    }
}
