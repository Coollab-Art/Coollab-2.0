// See `65-Time and FrameIndex Variable Types.md`

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct FrameIndexValue {
    frame_index: i64,
    /// Tracks whether this variable has been updated at least once.
    /// Used to skip the first increment so the first frame sees frame_index=0 (ISF spec).
    /// Also reset to false by Switcher on scene change.
    pub has_been_updated: bool,
}

impl FrameIndexValue {
    pub const ZERO: Self = Self {
        frame_index: 0,
        has_been_updated: false,
    };

    pub fn frame_index(&self) -> i64 {
        self.frame_index
    }

    pub fn set_frame_index(&mut self, value: i64) {
        self.frame_index = value;
    }

    pub fn increment(&mut self) {
        self.frame_index += 1;
    }

    pub fn reset(&mut self) {
        self.frame_index = 0;
        self.has_been_updated = false;
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FrameIndexMetadata {
    pub is_paused: bool,
}

impl FrameIndexMetadata {
    pub fn default_value(&self) -> FrameIndexValue {
        FrameIndexValue::ZERO
    }
}

#[expect(
    clippy::derivable_impls,
    reason = "an explicit `impl Default` documents that starting unpaused is a design choice"
)]
impl Default for FrameIndexMetadata {
    fn default() -> Self {
        Self { is_paused: false }
    }
}
