use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct EventValue {
    triggered: bool,
    pending: bool, // We want to make sure the event is true for one full frame, so whenever someone triggers it we delay it to the beginning of the next frame.
}

#[expect(
    clippy::derivable_impls,
    reason = "an explicit `impl Default` documents that an event starts untriggered"
)]
impl Default for EventValue {
    fn default() -> Self {
        Self {
            triggered: false,
            pending: false,
        }
    }
}

impl EventValue {
    /// An event that fired this frame when `triggered`.
    pub fn triggered_if(triggered: bool) -> Self {
        Self {
            triggered,
            pending: false,
        }
    }

    pub fn triggered(&self) -> bool {
        self.triggered
    }

    /// To make sure the event will be true for one full frame, we only trigger it at the beginning of the next frame.
    pub fn trigger_on_next_frame(&mut self) {
        self.pending = true;
    }

    pub fn on_frame_begin(&mut self) {
        self.triggered = self.pending;
        self.pending = false;
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default, schemars::JsonSchema)]
pub struct EventMetadata {}

impl EventMetadata {
    pub fn default_value(&self) -> EventValue {
        EventValue::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_delays_to_next_frame() {
        let mut event = EventValue::default();
        event.trigger_on_next_frame();
        // Same frame: still not visible.
        assert!(!event.triggered());
        event.on_frame_begin();
        // Next frame: visible.
        assert!(event.triggered());
    }

    #[test]
    fn event_stays_true_for_one_frame_then_clears() {
        let mut event = EventValue::default();
        event.trigger_on_next_frame();
        event.on_frame_begin();
        assert!(event.triggered());

        // Without another trigger, the next frame clears it.
        event.on_frame_begin();
        assert!(!event.triggered());
    }

    #[test]
    fn two_triggers_in_same_frame_still_only_fire_once() {
        let mut event = EventValue::default();
        event.trigger_on_next_frame();
        event.trigger_on_next_frame();
        event.on_frame_begin();
        assert!(event.triggered());
        event.on_frame_begin();
        assert!(!event.triggered());
    }
}
