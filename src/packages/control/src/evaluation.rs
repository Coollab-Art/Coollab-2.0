use crate::{Action, ButtonAction, ControlEvent, MappedRange, Motion, Takeover};
use slots::ValueRange;
use slots::prelude::*;
use utils::{Clamped, Result, user_error};

/// What a mapping remembers of its control between events, for its takeover:
/// kept per session, never saved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TakeoverState {
    /// Where the control was at its last event, for an absolute one: none
    /// until it moves.
    last_position: Option<f64>,
}

/// The value `action` makes of `motion`, for a target now `current` - an
/// Event's untriggered for an Event - or `None` when it changes nothing.
/// Errs on a `current` the action cannot drive (a toggle onto a Number).
pub fn evaluate(
    motion: Motion,
    action: &Action,
    current: &Value,
    state: &mut TakeoverState,
) -> Result<Option<Value>> {
    let new = match action {
        Action::Continuous { range, takeover } => {
            continuous(motion, range, *takeover, current, state)?
        }
        Action::Button(button) => match pressed_or_released(motion, state) {
            Some(Motion::Press) => pressed(button, current)?,
            Some(Motion::Release) => released(button, current)?,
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
    } = action
    else {
        return None;
    };
    let position = state.last_position?;
    position_of(range, current).ok()??;
    let in_sync = value_at(range, position, current).ok()? == *current;
    (!in_sync).then_some(position)
}

/// The first control `events` moved, for a mapping being learned: a release
/// never starts one, a button learns on its press.
pub fn learned_control(events: &[ControlEvent]) -> Option<&ControlEvent> {
    events
        .iter()
        .find(|event| !matches!(event.motion, Motion::Release))
}

fn continuous(
    motion: Motion,
    range: &MappedRange,
    takeover: Takeover,
    current: &Value,
    state: &mut TakeoverState,
) -> Result<Option<Value>> {
    let (position, takeover) = match motion {
        Motion::Position(position) => (position.clamped(0.0, 1.0), takeover),
        Motion::Press => (1.0, Takeover::Jump),
        Motion::Release => (0.0, Takeover::Jump),
        Motion::Step(detents) => return stepped(range, detents, current).map(Some),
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
fn pressed_or_released(motion: Motion, state: &mut TakeoverState) -> Option<Motion> {
    match motion {
        Motion::Press | Motion::Release => Some(motion),
        Motion::Step(_) => Some(Motion::Press),
        Motion::Position(position) => {
            let was_pressed = state.last_position.is_some_and(|last| last >= 0.5);
            state.last_position = Some(position);
            match (was_pressed, position >= 0.5) {
                (false, true) => Some(Motion::Press),
                (true, false) => Some(Motion::Release),
                _ => None,
            }
        }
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
        (MappedRange::Numbers { range, step }, Value::Integer(IntegerValue(integer))) => {
            let at = range.from_unit().applied(position).round();
            *integer = step.map_or(at, |step| step.snapped(at).round()) as i64;
        }
        (MappedRange::Numbers { range, step }, value) => {
            let Some(scalar) = value.scalar_mut() else {
                return Err(not_in_range(current));
            };
            let at = range.from_unit().applied(position);
            *scalar = step.map_or(at, |step| step.snapped(at));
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
/// options.
fn position_of(range: &MappedRange, current: &Value) -> Result<Option<f64>> {
    Ok(match (range, current) {
        (MappedRange::Numbers { range, .. }, current) => {
            let scalar = match current {
                Value::Integer(IntegerValue(integer)) => *integer as f64,
                current => current.scalar().ok_or_else(|| not_in_range(current))?,
            };
            Some(range.onto(ValueRange::new(0.0, 1.0)).applied(scalar))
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

/// `current` moved by `detents` along `range`: one per step of an integer or
/// an option, one 127th of the span of a number, as a MIDI control steps.
fn stepped(range: &MappedRange, detents: i64, current: &Value) -> Result<Value> {
    let mut value = current.clone();
    match (range, &mut value) {
        (MappedRange::Numbers { range, .. }, Value::Integer(IntegerValue(integer))) => {
            let (min, max) = integer_ends(range);
            *integer = integer
                .saturating_add(detents)
                .clamped(min.min(max), max.max(min));
        }
        (MappedRange::Numbers { .. }, _) => {
            let position = position_of(range, current)?.unwrap_or(0.0);
            return value_at(
                range,
                (position + detents as f64 / 127.0).clamped(0.0, 1.0),
                current,
            );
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

fn integer_ends(range: &ValueRange) -> (i64, i64) {
    (range.min.0.round() as i64, range.max.0.round() as i64)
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
