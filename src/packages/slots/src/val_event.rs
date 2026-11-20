use serde::{Deserialize, Serialize};

/// Whether something happened this step: a trigger written into a value store
/// holds for the one step it is applied at (`ValueStore::set`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct EventValue {
    triggered: bool,
}

#[expect(
    clippy::derivable_impls,
    reason = "an explicit `impl Default` documents that an event starts untriggered"
)]
impl Default for EventValue {
    fn default() -> Self {
        Self { triggered: false }
    }
}

impl EventValue {
    /// An event that fired this step when `triggered`.
    pub fn triggered_if(triggered: bool) -> Self {
        Self { triggered }
    }

    pub fn triggered(&self) -> bool {
        self.triggered
    }
}
