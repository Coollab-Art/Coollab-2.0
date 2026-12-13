use crate::{
    Control, ControlChangeId, ControlEvent, Evidence, Mapping, Motion, Reading, TakeoverState,
    evaluate,
};
use slots::prelude::*;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::time::Duration;
use utils::Result;
use web_time::Instant;

/// What a frame's events do through a host's mappings, each mapping named by an `Id` and driving
/// a value the host names by a target, each control change read as the host's reading of it says.
/// Keeps, per session and never saved, each mapping's [`TakeoverState`] between frames, the
/// control being learned, and what the control changes whose reading is still detected said so
/// far.
pub struct Router<Id> {
    takeovers: HashMap<Id, TakeoverState>,
    learning: Option<Learning>,
    /// What each mapped control change whose reading is still detected said this session, its
    /// learn's messages included.
    evidence: HashMap<ControlChangeId, Evidence>,
    /// The control change learned last, whose evidence waits for the host to map it.
    last_learned: Option<ControlChangeId>,
}

/// A control being learned: a control change's first messages tell how to read it.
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
    /// The readings detection revised this frame, one per control change, the learned one's
    /// included. Every mapping already evaluated with it; the host writes them as nothing to
    /// undo.
    pub revisions: Vec<(ControlChangeId, Reading)>,
}

/// How many messages of a control change being learned tell how to read it: it is learned at the
/// one that many, its later messages driving its mapping.
const LEARN_MESSAGES: usize = 3;
/// How long after its first message a control change being learned is learned anyway, from the
/// messages it sent: a single detent, a knob nudged once. Any other control is learned at once.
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
        self.learning.as_ref().map(Learning::decides_at)
    }

    /// Evaluates `events` in order through `mappings`, those the host found able to drive their
    /// target - each event seeing the values the ones before set, `current_of` giving a target's
    /// value before them and `reading_of` how the host reads a control change. With `learning`,
    /// the first control moved is learned, as of `now`, and its events drive nothing; the others
    /// still drive. Forgets the takeover of a mapping no longer listed.
    pub fn route<Target: Clone + PartialEq>(
        &mut self,
        events: &[ControlEvent],
        learning: bool,
        now: Instant,
        mappings: &[(Id, Target, &Mapping)],
        reading_of: impl Fn(&ControlChangeId) -> Reading,
        current_of: impl Fn(&Target) -> Option<Value>,
    ) -> Routed<Id, Target> {
        self.takeovers
            .retain(|id, _| mappings.iter().any(|(listed, _, _)| listed == id));
        // A control whose reading is still detected - learned this session, or mapped or reopened
        // with one - is revised by what it says, before the message telling it is evaluated.
        let still_detecting: HashSet<ControlChangeId> = (mappings.iter())
            .filter_map(|(_, _, mapping)| mapping.control.control_change())
            .filter(|control| reading_of(control).is_detecting())
            .collect();
        self.evidence.retain(|control, _| {
            self.last_learned.as_ref() == Some(control) || still_detecting.contains(control)
        });
        for control in still_detecting {
            self.evidence.entry(control).or_default();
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
            let control_change = event.control.control_change();
            if let (Motion::ControlChange(value), Some(control)) = (event.motion, &control_change)
                && let Some(evidence) = self.evidence.get_mut(control)
            {
                evidence.hear(value);
            }
            let is_mapped =
                (mappings.iter()).any(|(_, _, mapping)| mapping.control == event.control);
            if routed.learned.as_ref() == Some(&event.control) || !is_mapped {
                continue;
            }
            let reading = match &control_change {
                Some(control) => revise_with(
                    control,
                    self.evidence.get(control),
                    &reading_of,
                    &mut routed.revisions,
                ),
                // Read only for a control change's messages.
                None => Reading::unheard(),
            };
            self.drive_mappings(event, reading, mappings, &current_of, &mut routed);
        }
        if learning && routed.learned.is_none() {
            self.finish_learning(now, &reading_of, &mut routed);
        }
        routed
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
    /// `now`: a control change's revise the host's reading of it while that is still detected.
    fn finish_learning<Target>(
        &mut self,
        now: Instant,
        reading_of: &impl Fn(&ControlChangeId) -> Reading,
        routed: &mut Routed<Id, Target>,
    ) {
        let Some(Learning {
            control, evidence, ..
        }) = self.learning.take_if(|learning| learning.is_decided(now))
        else {
            return;
        };
        if let Some(control_change) = control.control_change() {
            revise_with(
                &control_change,
                Some(&evidence),
                reading_of,
                &mut routed.revisions,
            );
            self.evidence.insert(control_change.clone(), evidence);
            self.last_learned = Some(control_change);
        }
        routed.learned = Some(control);
    }
}

impl Learning {
    fn decides_at(&self) -> Instant {
        self.first_heard_at + LEARN_PAUSE
    }

    /// Whether its messages tell how to read it as of `now`: at once for any but a control
    /// change.
    fn is_decided(&self, now: Instant) -> bool {
        self.control.control_change().is_none()
            || self.evidence.count() >= LEARN_MESSAGES
            || now >= self.decides_at()
    }
}

/// How `control` reads, as this frame's `revisions` left it, else as its host reads it, revised
/// by `evidence` while still detected: a revision is added to `revisions`.
fn revise_with(
    control: &ControlChangeId,
    evidence: Option<&Evidence>,
    reading_of: &impl Fn(&ControlChangeId) -> Reading,
    revisions: &mut Vec<(ControlChangeId, Reading)>,
) -> Reading {
    let reading = (revisions.iter())
        .find(|(revised, _)| revised == control)
        .map_or_else(|| reading_of(control), |(_, reading)| *reading);
    match evidence.and_then(|evidence| reading.revised(evidence)) {
        Some(revised) => {
            upsert(revisions, control.clone(), revised);
            revised
        }
        None => reading,
    }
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
