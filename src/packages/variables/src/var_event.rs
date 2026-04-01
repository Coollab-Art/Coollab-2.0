use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EventData {
    triggered: bool,
    pending: bool, // We want to make sure the event is true for one full frame, so whenever someone triggers it we delay it to the beginning of the next frame.
}

#[allow(clippy::derivable_impls)]
impl Default for EventData {
    fn default() -> Self {
        Self {
            triggered: false,
            pending: false,
        }
    }
}

impl EventData {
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

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct EventMetadata {}
