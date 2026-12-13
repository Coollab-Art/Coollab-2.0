use crate::{
    Control, ControlEvent, ControlKind, Evidence, Mapping, Motion, Reading, TakeoverState, evaluate,
};
use slots::prelude::*;
use std::collections::HashMap;
use std::hash::Hash;
use std::time::Duration;
use utils::Result;
use web_time::Instant;

/// What a frame's events do through a host's mappings, each mapping named by an `Id` and driving
/// a value the host names by a target, each control read as the host's reading of it says. Keeps,
/// per session and never saved, each mapping's [`TakeoverState`] between frames, the control
/// being learned, and what the control changes whose reading is still detected said so far.
pub struct Router<Id> {
    takeovers: HashMap<Id, TakeoverState>,
    learning: Option<Learning>,
    /// What each mapped control change whose reading is still detected said this session, its
    /// learn's messages included.
    evidence: HashMap<Control, Evidence>,
    /// The control learned last, whose evidence waits for the host to map it.
    last_learned: Option<Control>,
}

/// A control change being learned: how to read it is told by its first messages.
struct Learning {
    control: Control,
    first_heard_at: Instant,
    evidence: Evidence,
}

/// What [`Router::route`] made of a frame's events, for the host to apply.
pub struct Routed<Id, Target> {
    /// The control learned, when one was awaited: its events drive nothing. How to read it, when
    /// its messages told more than the host knew, is among the `revisions`.
    pub learned: Option<Control>,
    /// The value each target ends the frame at, in the order they were first set: a fader's many
    /// messages in one frame set it once.
    pub values: Vec<(Target, Value)>,
    /// The Event each press triggers, one per press.
    pub triggers: Vec<Target>,
    /// What went wrong evaluating each mapping, or that nothing did, in the order evaluated.
    pub outcomes: Vec<(Id, Result<()>)>,
    /// The reading detection revised, for each control it revised - the control learned
    /// included -, every mapping of it already evaluated with it: the app learning, not the user
    /// editing, so the host writes it as nothing to undo.
    pub revisions: Vec<(Control, Reading)>,
}

/// How many messages of a control change being learned tell how to read it.
const LEARN_MESSAGES: usize = 3;
/// How long after its first message a control change being learned is learned anyway, from the
/// messages it sent: a single detent, a knob nudged once.
const LEARN_PAUSE: Duration = Duration::from_millis(250);

impl<Id: Copy + Eq + Hash> Default for Router<Id> {
    fn default() -> Self {
        Self {
            takeovers: HashMap::new(),
            learning: None,
            evidence: HashMap::new(),
            last_learned: None,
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

    /// When the control change being learned is learned even if it sends nothing more: the host
    /// routes a frame then.
    pub fn learn_decides_at(&self) -> Option<Instant> {
        (self.learning.as_ref()).map(|learning| learning.first_heard_at + LEARN_PAUSE)
    }

    /// Evaluates `events` in order through `mappings`, those the host found able to drive their
    /// target - each event seeing the values the ones before set, `current_of` giving a target's
    /// value before them and `reading_of` how the host reads a control, once it has a reading
    /// of it. With `learning`, the first control moved is learned and its events skipped; the
    /// others still drive. A control change is learned from its first messages, at the third or
    /// a pause after the first, whichever comes first, as of `now`. A control whose reading is
    /// still detected - learned this session, or mapped or reopened with one - is revised by what
    /// it says, before the message that told it is evaluated. Forgets the takeover of a mapping
    /// no longer listed.
    pub fn route<Target: Clone + PartialEq>(
        &mut self,
        events: &[ControlEvent],
        learning: bool,
        now: Instant,
        mappings: &[(Id, Target, &Mapping)],
        reading_of: impl Fn(&Control) -> Option<Reading>,
        current_of: impl Fn(&Target) -> Option<Value>,
    ) -> Routed<Id, Target> {
        self.takeovers
            .retain(|id, _| mappings.iter().any(|(listed, _, _)| listed == id));
        let is_detected = |control: &Control| {
            matches!(control.kind, ControlKind::ControlChange(_))
                && current_reading(control, &reading_of, &[]).is_detecting()
        };
        self.evidence.retain(|control, _| {
            self.last_learned.as_ref() == Some(control)
                || (mappings.iter())
                    .any(|(_, _, mapping)| mapping.control == *control && is_detected(control))
        });
        for (_, _, mapping) in mappings {
            if is_detected(&mapping.control) && !self.evidence.contains_key(&mapping.control) {
                self.evidence
                    .insert(mapping.control.clone(), Evidence::default());
            }
        }
        if !learning {
            self.learning = None;
        }
        let mut routed = Routed {
            learned: None,
            values: Vec::new(),
            triggers: Vec::new(),
            outcomes: Vec::new(),
            revisions: Vec::new(),
        };
        for event in events {
            if learning && routed.learned.is_none() && self.take_for_learning(event, now) {
                self.finish_learning(now, &reading_of, &mut routed);
                continue;
            }
            if let Motion::ControlChange(value) = event.motion
                && let Some(evidence) = self.evidence.get_mut(&event.control)
            {
                evidence.hear(value);
            }
            if routed.learned.as_ref() == Some(&event.control) {
                continue;
            }
            let reading = self.revise(&event.control, &reading_of, &mut routed);
            self.drive_mappings(event, reading, mappings, &current_of, &mut routed);
        }
        if learning && routed.learned.is_none() {
            self.finish_learning(now, &reading_of, &mut routed);
        }
        routed
    }

    /// How `control` reads as this frame left it, revised by what it said while its reading is
    /// still detected: a revision is added to `routed`.
    fn revise<Target>(
        &self,
        control: &Control,
        reading_of: &impl Fn(&Control) -> Option<Reading>,
        routed: &mut Routed<Id, Target>,
    ) -> Reading {
        let reading = current_reading(control, reading_of, &routed.revisions);
        let revised = (self.evidence.get(control)).and_then(|evidence| reading.revised(evidence));
        match revised {
            Some(revised) => {
                upsert(&mut routed.revisions, control.clone(), revised);
                revised
            }
            None => reading,
        }
    }

    /// Evaluates `event` through each of `mappings` its control drives, its control changes read
    /// as `reading` says, into `routed`.
    fn drive_mappings<Target: Clone + PartialEq>(
        &mut self,
        event: &ControlEvent,
        reading: Reading,
        mappings: &[(Id, Target, &Mapping)],
        current_of: &impl Fn(&Target) -> Option<Value>,
        routed: &mut Routed<Id, Target>,
    ) {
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
            let outcome = evaluate(event.motion, reading, &mapping.action, &current, takeover);
            match &outcome {
                Ok(None) | Err(_) => {}
                Ok(Some(Value::Event(_))) => routed.triggers.push(target.clone()),
                Ok(Some(value)) => upsert(&mut routed.values, target.clone(), value.clone()),
            }
            routed.outcomes.push((*id, outcome.map(drop)));
        }
    }

    /// Whether `event` is of the control being learned, or starts learning one: heard by the
    /// learn if it is, so it drives nothing.
    fn take_for_learning(&mut self, event: &ControlEvent, now: Instant) -> bool {
        let learning = match &mut self.learning {
            Some(learning) if learning.control == event.control => learning,
            Some(_) => return false,
            // A release never starts one: a button learns on its press.
            None if event.motion == Motion::Release => return false,
            None => self.learning.insert(Learning {
                control: event.control.clone(),
                first_heard_at: now,
                evidence: Evidence::default(),
            }),
        };
        if let Motion::ControlChange(value) = event.motion {
            learning.evidence.hear(value);
        }
        true
    }

    /// The control being learned, into `routed`, once its messages tell how to read it as of
    /// `now` - at once for any but a control change, whose messages revise the host's reading of
    /// it while that is still detected.
    fn finish_learning<Target>(
        &mut self,
        now: Instant,
        reading_of: &impl Fn(&Control) -> Option<Reading>,
        routed: &mut Routed<Id, Target>,
    ) {
        let Some(learning) = &self.learning else {
            return;
        };
        let is_control_change = matches!(learning.control.kind, ControlKind::ControlChange(_));
        let decides = !is_control_change
            || learning.evidence.count() >= LEARN_MESSAGES
            || self.learn_decides_at().is_some_and(|at| now >= at);
        if !decides {
            return;
        }
        let Some(Learning {
            control, evidence, ..
        }) = self.learning.take()
        else {
            return;
        };
        if is_control_change {
            let reading = current_reading(&control, reading_of, &routed.revisions);
            if let Some(revised) = reading.revised(&evidence) {
                upsert(&mut routed.revisions, control.clone(), revised);
            }
            self.evidence.insert(control.clone(), evidence);
            self.last_learned = Some(control.clone());
        }
        routed.learned = Some(control);
    }
}

/// How `control` reads: as revised this frame, else as its host reads it, else as a control none
/// of whose messages was heard.
fn current_reading(
    control: &Control,
    reading_of: &impl Fn(&Control) -> Option<Reading>,
    revisions: &[(Control, Reading)],
) -> Reading {
    (revisions.iter())
        .find(|(revised, _)| revised == control)
        .map(|(_, reading)| *reading)
        .or_else(|| reading_of(control))
        .unwrap_or(Reading::unheard(control.kind))
}

/// Sets the value of `key` in `entries` to `value`, added last when it has none.
fn upsert<Key: PartialEq, Entry>(entries: &mut Vec<(Key, Entry)>, key: Key, value: Entry) {
    match entries.iter_mut().find(|(set, _)| *set == key) {
        Some((_, set)) => *set = value,
        None => entries.push((key, value)),
    }
}

#[cfg(test)]
mod tests;
