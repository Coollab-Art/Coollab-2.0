use crate::{Control, ControlEvent, Mapping, TakeoverState, evaluate, learned_control};
use slots::prelude::*;
use std::collections::HashMap;
use std::hash::Hash;
use utils::Result;

/// What a frame's events do through a host's mappings, each mapping named by an `Id` and driving
/// a value the host names by a target. Keeps each mapping's [`TakeoverState`] between frames:
/// per session, never saved.
pub struct Router<Id> {
    takeovers: HashMap<Id, TakeoverState>,
}

/// What [`Router::route`] made of a frame's events, for the host to apply.
pub struct Routed<Id, Target> {
    /// The control learned, when one was awaited: its events drive nothing.
    pub learned: Option<Control>,
    /// The value each target ends the frame at, in the order they were first set: a fader's many
    /// messages in one frame set it once.
    pub values: Vec<(Target, Value)>,
    /// The Event each press triggers, one per press.
    pub triggers: Vec<Target>,
    /// What went wrong evaluating each mapping, or that nothing did, in the order evaluated.
    pub outcomes: Vec<(Id, Result<()>)>,
}

impl<Id: Copy + Eq + Hash> Default for Router<Id> {
    fn default() -> Self {
        Self {
            takeovers: HashMap::new(),
        }
    }
}

impl<Id: Copy + Eq + Hash> Router<Id> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Where the control of the mapping `id` was last, if it has moved this session.
    pub fn takeover(&self, id: Id) -> Option<&TakeoverState> {
        self.takeovers.get(&id)
    }

    /// Evaluates `events` in order through `mappings`, those the host found able to drive their
    /// target - each event seeing the values the ones before set, `current_of` giving a target's
    /// value before them. With `learning`, the first control moved is learned and its events
    /// skipped; the others still drive. Forgets the takeover of a mapping no longer listed.
    pub fn route<Target: Clone + PartialEq>(
        &mut self,
        events: &[ControlEvent],
        learning: bool,
        mappings: &[(Id, Target, &Mapping)],
        current_of: impl Fn(&Target) -> Option<Value>,
    ) -> Routed<Id, Target> {
        self.takeovers
            .retain(|id, _| mappings.iter().any(|(listed, _, _)| listed == id));
        let learned = learning
            .then(|| learned_control(events))
            .flatten()
            .map(|event| event.control.clone());
        let mut routed = Routed {
            learned,
            values: Vec::new(),
            triggers: Vec::new(),
            outcomes: Vec::new(),
        };
        for event in events {
            if routed.learned.as_ref() == Some(&event.control) {
                continue;
            }
            for (id, target, mapping) in mappings {
                if mapping.control != event.control {
                    continue;
                }
                let set_this_frame = (routed.values.iter())
                    .find(|(set, _)| set == target)
                    .map(|(_, value)| value.clone());
                let Some(current) = set_this_frame.or_else(|| current_of(target)) else {
                    continue;
                };
                let takeover = self.takeovers.entry(*id).or_default();
                let outcome = evaluate(event.motion, &mapping.action, &current, takeover);
                match &outcome {
                    Ok(None) | Err(_) => {}
                    Ok(Some(Value::Event(_))) => routed.triggers.push(target.clone()),
                    Ok(Some(value)) => {
                        match routed.values.iter_mut().find(|(set, _)| set == target) {
                            Some((_, set)) => *set = value.clone(),
                            None => routed.values.push((target.clone(), value.clone())),
                        }
                    }
                }
                routed.outcomes.push((*id, outcome.map(drop)));
            }
        }
        routed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, ControlKind, DeviceName, MappedRange, Motion, Takeover};
    use slots::{ValueRange, ValueType};

    fn slider(index: u8) -> Control {
        Control {
            device: DeviceName("Test".into()),
            channel: 0,
            kind: ControlKind::Slider(index),
        }
    }

    fn mapping(control: Control) -> Mapping {
        Mapping {
            control,
            action: Action::Continuous {
                range: MappedRange::Numbers {
                    range: ValueRange::new(0.0, 1.0),
                    step: None,
                },
                takeover: Takeover::Jump,
            },
            learned_for: ValueType::Number,
        }
    }

    fn moved(control: &Control, position: f64) -> ControlEvent {
        ControlEvent {
            control: control.clone(),
            motion: Motion::Position(position),
        }
    }

    /// A fader's many messages in one frame set its value once, to the last.
    #[test]
    fn a_target_is_set_once_per_frame() {
        let mapping = mapping(slider(0));
        let mut router = Router::new();
        let events = [moved(&slider(0), 0.2), moved(&slider(0), 0.7)];
        let routed = router.route(&events, false, &[(0, "value", &mapping)], |_| {
            Some(Value::Number(NumberValue(0.0)))
        });
        assert_eq!(routed.values, [("value", Value::Number(NumberValue(0.7)))]);
    }

    /// Learning skips the learned control's events, never another's.
    #[test]
    fn learning_skips_only_the_learned_control() {
        let mapping = mapping(slider(1));
        let mut router = Router::new();
        let events = [moved(&slider(0), 0.2), moved(&slider(1), 0.7)];
        let routed = router.route(&events, true, &[(0, "value", &mapping)], |_| {
            Some(Value::Number(NumberValue(0.0)))
        });
        assert_eq!(routed.learned, Some(slider(0)));
        assert_eq!(routed.values, [("value", Value::Number(NumberValue(0.7)))]);
    }
}
