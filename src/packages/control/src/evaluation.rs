use crate::{
    Action, ButtonAction, MappedRange, Motion, RangeScale, Reading, ReadingMode, Takeover,
};
use slots::prelude::*;
use slots::{Step, ValueRange};
use utils::{Clamped, Result, user_error};

/// What a mapping remembers of its control between events, for its takeover:
/// kept per session, never saved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TakeoverState {
    /// Where the control was at its last event, for an absolute one: none
    /// until it moves.
    last_position: Option<f64>,
}

/// A [`Motion`] once its mapping's reading said what a control change means.
#[derive(Clone, Copy, Debug)]
enum ReadMotion {
    Position(f64),
    Press,
    Release,
    /// An endless encoder turned by this many detents, negative for the other way.
    Step(i64),
}

/// The value `action` makes of `motion`, its control changes read as `reading` says, for a
/// target now `current` - an Event's untriggered for an Event - or `None` when it changes
/// nothing. Errs on a `current` the action cannot drive (a toggle onto a Number).
pub fn evaluate(
    motion: Motion,
    reading: Reading,
    action: &Action,
    current: &Value,
    state: &mut TakeoverState,
) -> Result<Option<Value>> {
    let read = read_as(motion, reading);
    let new = match action {
        Action::Continuous { range, takeover } => {
            continuous(read, range, *takeover, current, state)?
        }
        Action::Button(button) => match pressed_or_released(read, state) {
            Some(ReadMotion::Press) => pressed(button, current)?,
            Some(ReadMotion::Release) => released(button, current)?,
            _ => None,
        },
    };
    Ok(new.filter(|new| new != current))
}

/// Where a control that picks its value up is, while it waits to pass it:
/// `None` once it follows the control, for a control not yet moved, whose
/// position is unknown, or for a value with no place along the range (an Enum
/// off its options), which its next move takes at once.
pub fn pickup_position(action: &Action, current: &Value, state: &TakeoverState) -> Option<f64> {
    let Action::Continuous {
        range,
        takeover: Takeover::Pickup,
        ..
    } = action
    else {
        return None;
    };
    let position = state.last_position?;
    position_of(range, current).ok()??;
    let in_sync = value_at(range, position, current).ok()? == *current;
    (!in_sync).then_some(position)
}

/// `motion` as `reading` says: a control change a position, or an encoder's step.
fn read_as(motion: Motion, reading: Reading) -> ReadMotion {
    match motion {
        Motion::Position(position) => ReadMotion::Position(position),
        Motion::ControlChange(value) => match reading.mode {
            ReadingMode::Absolute => ReadMotion::Position(f64::from(u8::from(value)) / 127.0),
            ReadingMode::Relative(encoding) => ReadMotion::Step(encoding.detents(value)),
        },
        Motion::Press => ReadMotion::Press,
        Motion::Release => ReadMotion::Release,
    }
}

fn continuous(
    motion: ReadMotion,
    range: &MappedRange,
    takeover: Takeover,
    current: &Value,
    state: &mut TakeoverState,
) -> Result<Option<Value>> {
    let (position, takeover) = match motion {
        ReadMotion::Position(position) => (position.clamped(0.0, 1.0), takeover),
        ReadMotion::Press => (1.0, Takeover::Jump),
        ReadMotion::Release => (0.0, Takeover::Jump),
        // A step never jumps, so it needs no takeover.
        ReadMotion::Step(detents) => return stepped(range, detents, current).map(Some),
    };
    let last = state.last_position.replace(position);
    let at_position = value_at(range, position, current)?;
    Ok(match takeover {
        Takeover::Jump => Some(at_position),
        Takeover::Pickup => {
            let in_sync = match last {
                Some(last) => value_at(range, last, current)? == *current,
                None => false,
            };
            // A value past an end of the range is caught at that end; one with no place along it
            // (an Enum off its options) at once.
            let crossed = match (last, position_of(range, current)?) {
                (_, None) => true,
                (Some(last), Some(value)) => {
                    let value = value.clamped(0.0, 1.0);
                    last.min(position) <= value && value <= last.max(position)
                }
                (None, Some(_)) => false,
            };
            (in_sync || crossed || at_position == *current).then_some(at_position)
        }
        Takeover::ValueScaling => {
            let Some(value) = position_of(range, current)? else {
                // No place along the range to scale from: the control takes it at once.
                return Ok(Some(at_position));
            };
            let Some(last) = last else {
                return Ok(None);
            };
            let value = value.clamped(0.0, 1.0);
            // Moving towards an end covers what is left of the value's way there in what is left
            // of the control's, so both reach it together.
            let scaled = if position > last {
                if last >= 1.0 {
                    value
                } else {
                    value + (position - last) * (1.0 - value) / (1.0 - last)
                }
            } else if last <= 0.0 {
                value
            } else {
                value - (last - position) * value / last
            };
            Some(value_at(range, scaled.clamped(0.0, 1.0), current)?)
        }
    })
}

/// A continuous control seen as a button: pressed when it goes past its
/// middle, released when it comes back.
fn pressed_or_released(motion: ReadMotion, state: &mut TakeoverState) -> Option<ReadMotion> {
    let position = match motion {
        ReadMotion::Press | ReadMotion::Release => return Some(motion),
        // An encoder's turn presses; one of no detents does nothing.
        ReadMotion::Step(0) => return None,
        ReadMotion::Step(_) => return Some(ReadMotion::Press),
        ReadMotion::Position(position) => position,
    };
    let was_pressed = state.last_position.is_some_and(|last| last >= 0.5);
    state.last_position = Some(position);
    match (was_pressed, position >= 0.5) {
        (false, true) => Some(ReadMotion::Press),
        (true, false) => Some(ReadMotion::Release),
        _ => None,
    }
}

fn pressed(button: &ButtonAction, current: &Value) -> Result<Option<Value>> {
    Ok(Some(match (button, current) {
        (ButtonAction::Trigger, Value::Event(_)) => Value::Event(EventValue::triggered_if(true)),
        (ButtonAction::Toggle, Value::Bool(BoolValue(checked))) => Value::Bool(BoolValue(!checked)),
        (ButtonAction::Hold, Value::Bool(_)) => Value::Bool(BoolValue(true)),
        (ButtonAction::Set(value), current) if value.value_type() == current.value_type() => {
            value.clone()
        }
        (ButtonAction::NextOption(options), Value::Enum(selected)) => {
            let next = (selected.index_in(options)).map_or(0, |index| (index + 1) % options.len());
            Value::Enum(EnumValue::from_index(next, options)?)
        }
        (button, current) => return Err(cannot_drive(button, current)),
    }))
}

fn released(button: &ButtonAction, current: &Value) -> Result<Option<Value>> {
    match (button, current) {
        (ButtonAction::Hold, Value::Bool(_)) => Ok(Some(Value::Bool(BoolValue(false)))),
        (ButtonAction::Hold, current) => Err(cannot_drive(button, current)),
        (
            ButtonAction::Trigger
            | ButtonAction::Toggle
            | ButtonAction::Set(_)
            | ButtonAction::NextOption(_),
            _,
        ) => Ok(None),
    }
}

fn cannot_drive(button: &ButtonAction, current: &Value) -> utils::Error {
    let action = match button {
        ButtonAction::Trigger => "trigger",
        ButtonAction::Toggle => "toggle",
        ButtonAction::Hold => "hold",
        ButtonAction::Set(_) => "set",
        ButtonAction::NextOption(_) => "step through options",
    };
    user_error!(
        "a button cannot {action} a {} value",
        current.variant_name()
    )
    .fix("map the control again")
}

/// The value of `current`'s ValueType at `position` along `range`.
fn value_at(range: &MappedRange, position: f64, current: &Value) -> Result<Value> {
    let mut value = current.clone();
    match (range, &mut value) {
        (MappedRange::Numbers { range, step, scale }, value) => {
            let at = scale.number_at(*range, position)?;
            set_number(value, step.map_or(at, |step| step.snapped(at)))?;
        }
        (MappedRange::Options(options), Value::Enum(selected)) => {
            *selected = EnumValue::from_index(option_at(options, position), options)?;
        }
        (MappedRange::Bool, Value::Bool(BoolValue(checked))) => *checked = position >= 0.5,
        (MappedRange::Options(_) | MappedRange::Bool, _) => return Err(not_in_range(current)),
    }
    Ok(value)
}

/// Where `current` is along `range`, `None` for an Enum value off its
/// options, or a number a logarithmic range never reaches (0, or one of the other sign).
fn position_of(range: &MappedRange, current: &Value) -> Result<Option<f64>> {
    Ok(match (range, current) {
        (MappedRange::Numbers { range, scale, .. }, current) => {
            scale.position_of_number(*range, number_of(current)?)?
        }
        (MappedRange::Options(options), Value::Enum(selected)) => {
            selected.index_in(options).map(|index| match options.len() {
                1 => 0.0,
                count => index as f64 / (count - 1) as f64,
            })
        }
        (MappedRange::Bool, Value::Bool(BoolValue(checked))) => Some(f64::from(u8::from(*checked))),
        (MappedRange::Options(_) | MappedRange::Bool, _) => return Err(not_in_range(current)),
    })
}

/// `current` moved by `detents` along `range`: one per step of an option; by the range's
/// step for a number on one, else by 1 for an integer and by a 127th of the range along its
/// scale for any other number, as a MIDI control steps. Held at the range's ends, but never
/// jumping: a value already past one only comes back.
fn stepped(range: &MappedRange, detents: i64, current: &Value) -> Result<Value> {
    let mut value = current.clone();
    match (range, &mut value) {
        (MappedRange::Numbers { range, step, scale }, value) => {
            let number = number_of(current)?;
            let moved = match (step, matches!(value, Value::Integer(_))) {
                (Some(step), _) => {
                    stepped_number(*range, number, step.size() * detents as f64, Some(*step))
                }
                (None, true) => stepped_number(*range, number, detents as f64, None),
                (None, false) => {
                    let position = scale.position_of_number(*range, number)?.unwrap_or(0.0);
                    let moved = (position + detents as f64 / 127.0)
                        .clamped(position.min(0.0), position.max(1.0));
                    scale.number_at(*range, moved)?
                }
            };
            set_number(value, moved)?;
        }
        (MappedRange::Options(options), Value::Enum(selected)) => {
            let index = selected.index_in(options).unwrap_or(0) as i64;
            let index = index
                .saturating_add(detents)
                .clamped(0, options.len() as i64 - 1);
            *selected = EnumValue::from_index(index as usize, options)?;
        }
        (MappedRange::Bool, Value::Bool(BoolValue(checked))) => *checked = detents > 0,
        (MappedRange::Options(_) | MappedRange::Bool, _) => return Err(not_in_range(current)),
    }
    Ok(value)
}

/// `number` moved by `by`, on `step` if there is one, held at `range`'s ends unless it is
/// already past one.
fn stepped_number(range: ValueRange, number: f64, by: f64, step: Option<Step>) -> f64 {
    let (low, high) = (range.min.0.min(range.max.0), range.min.0.max(range.max.0));
    let moved = step.map_or(number + by, |step| step.snapped(number + by));
    moved.clamped(low.min(number), high.max(number))
}

impl RangeScale {
    /// The number at `position` along `range`, spread as this says: the inverse of
    /// [`Self::position_of_number`].
    fn number_at(self, range: ValueRange, position: f64) -> Result<f64> {
        match self {
            RangeScale::Linear => Ok(range.from_unit().applied(position)),
            RangeScale::Logarithmic => {
                let (log_min, log_max) = logarithmic_ends(range)?;
                Ok(range.min.0.signum() * (log_min + position * (log_max - log_min)).exp())
            }
        }
    }

    /// Where `number` is along `range`, spread as this says: `None` for one a logarithmic scale
    /// never reaches.
    fn position_of_number(self, range: ValueRange, number: f64) -> Result<Option<f64>> {
        match self {
            RangeScale::Linear => Ok(Some(range.onto(ValueRange::new(0.0, 1.0)).applied(number))),
            RangeScale::Logarithmic => {
                let (log_min, log_max) = logarithmic_ends(range)?;
                if number * range.min.0 <= 0.0 {
                    return Ok(None);
                }
                if log_max == log_min {
                    return Ok(Some(0.0));
                }
                Ok(Some((number.abs().ln() - log_min) / (log_max - log_min)))
            }
        }
    }
}

/// The logarithms of `range`'s ends' magnitudes, or why a logarithmic scale can't span it.
fn logarithmic_ends(range: ValueRange) -> Result<(f64, f64)> {
    RangeScale::Logarithmic.verify_spans(range)?;
    Ok((range.min.0.abs().ln(), range.max.0.abs().ln()))
}

/// `current` as a number: an integer's, or a scalar's.
fn number_of(current: &Value) -> Result<f64> {
    match current {
        Value::Integer(IntegerValue(integer)) => Ok(*integer as f64),
        current => current.scalar().ok_or_else(|| not_in_range(current)),
    }
}

/// Sets `value` to `number`, the inverse of [`number_of`]: an integer's rounded.
fn set_number(value: &mut Value, number: f64) -> Result<()> {
    match value {
        Value::Integer(IntegerValue(integer)) => *integer = number.round() as i64,
        value => match value.scalar_mut() {
            Some(scalar) => *scalar = number,
            None => return Err(not_in_range(value)),
        },
    }
    Ok(())
}

/// The option at `position`, the travel cut into one equal part per option.
fn option_at(options: &[EnumOption], position: f64) -> usize {
    let last = options.len().saturating_sub(1);
    ((position * options.len() as f64) as usize).min(last)
}

fn not_in_range(current: &Value) -> utils::Error {
    user_error!(
        "the mapped range cannot set a {} value",
        current.variant_name()
    )
    .fix("map the control again")
}

#[cfg(test)]
mod tests;
