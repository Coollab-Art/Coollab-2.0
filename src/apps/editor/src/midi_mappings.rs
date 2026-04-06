// See `MIDI Controller Support.md`
use runtime::midi::{MidiAction, MidiEvent, MidiEventId, MidiEventKind};
use std::time::Instant;
use variables::prelude::*;

/// What the user wants to map: a variable + optionally a fixed value to set.
pub struct LearnTarget {
    pub variable_id: VariableId,
    /// If Some: create SetValue action (for buttons AND knobs that should set a fixed value).
    /// If None: create MapContinuous action (knobs/faders/pitch bend map to variable range).
    /// TODO: future UI to pick value when it's None and a button event is received.
    pub value_to_set: Option<VariableData>,
}

/// Learn mode state. Toggle on/off from the MIDI settings panel.
/// While active, clickable items in the UI become learn targets.
pub struct MidiLearnState {
    /// Whether learn mode is active (toggled by button in MIDI settings).
    pub active: bool,
    /// The currently selected target (set by clicking a variable/scene while in learn mode).
    pub target: Option<LearnTarget>,
    /// Briefly highlight the variable that was just triggered by a MIDI event (when no target is selected).
    /// Stores the variable ID and the instant it was triggered, so the UI can fade it out.
    pub last_triggered: Option<(VariableId, Instant)>,
}

impl MidiLearnState {
    pub fn new() -> Self {
        Self {
            active: false,
            target: None,
            last_triggered: None,
        }
    }

    pub fn toggle(&mut self) {
        self.active = !self.active;
        if !self.active {
            self.target = None;
            self.last_triggered = None;
        }
    }

    pub fn set_target(&mut self, target: LearnTarget) {
        self.target = Some(target);
    }

    /// Check if a specific variable is the current learn target.
    pub fn is_target(&self, variable_id: &VariableId) -> bool {
        self.target
            .as_ref()
            .is_some_and(|t| t.variable_id == *variable_id)
    }

    /// Returns the opacity (0.0..1.0) of the "last triggered" highlight for a variable.
    /// Fades out over 500ms.
    pub fn trigger_opacity(&self, variable_id: &VariableId) -> f64 {
        const FADE_DURATION_SECONDS: f64 = 0.5;
        let Some((id, instant)) = &self.last_triggered else {
            return 0.0;
        };
        if *id != *variable_id {
            return 0.0;
        }
        let elapsed = instant.elapsed().as_secs_f64();
        (1.0 - elapsed / FADE_DURATION_SECONDS).max(0.0)
    }
}

/// Try to complete a learn from an incoming MIDI event.
/// Returns the (MidiEventId, MidiAction) pair if the learn is successful, None if the event
/// should be ignored (e.g. NoteOff during learn).
fn complete_learn(event: &MidiEvent, target: &LearnTarget) -> Option<(MidiEventId, MidiAction)> {
    let event_id = event.to_id();

    match &event.kind {
        MidiEventKind::NoteOn { .. } | MidiEventKind::ProgramChange { .. } => {
            // Button events: need a value_to_set, otherwise we can't create a meaningful mapping.
            let value = target.value_to_set.clone()?;
            Some((
                event_id,
                MidiAction::SetValue {
                    variable_id: target.variable_id.clone(),
                    value,
                },
            ))
        }
        MidiEventKind::ControlChange { .. } | MidiEventKind::PitchBend { .. } => {
            // Continuous events: use SetValue if value_to_set is provided, otherwise MapContinuous.
            let action = match &target.value_to_set {
                Some(value) => MidiAction::SetValue {
                    variable_id: target.variable_id.clone(),
                    value: value.clone(),
                },
                None => MidiAction::MapContinuous {
                    variable_id: target.variable_id.clone(),
                },
            };
            Some((event_id, action))
        }
        MidiEventKind::NoteOff { .. } => None,
    }
}

/// Process MIDI events for learn mode. If a target is selected and a MIDI event arrives,
/// create the mapping but stay in learn mode (target is cleared, mode stays active).
/// If no target is selected, briefly highlight the variable controlled by incoming events.
/// Returns the remaining events that were not consumed by learn.
pub fn process_learn(
    events: Vec<MidiEvent>,
    learn_state: &mut MidiLearnState,
    midi_manager: &mut runtime::midi::MidiManager,
) -> Vec<MidiEvent> {
    if !learn_state.active {
        return events;
    }

    // If we have a target, try to learn from the first relevant event
    if let Some(target) = &learn_state.target {
        let mut remaining = Vec::new();
        let mut learned = false;

        for event in events {
            if !learned {
                if let Some((event_id, action)) = complete_learn(&event, target) {
                    midi_manager.add_mapping(event_id, action);
                    learned = true;
                    continue;
                }
            }
            remaining.push(event);
        }

        if learned {
            // Clear target but stay in learn mode so user can map more things.
            learn_state.target = None;
        }

        return remaining;
    }

    // No target selected: highlight the variable that existing mappings would trigger
    for event in &events {
        let event_id = event.to_id();
        if let Some(variable_id) = midi_manager.variable_for_event(&event_id) {
            learn_state.last_triggered = Some((variable_id.clone(), Instant::now()));
            break;
        }
    }

    events
}
