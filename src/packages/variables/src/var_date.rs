use serde::{Deserialize, Serialize};

/// Stored as a vec4: (year, month, day, seconds_since_midnight).
/// Matches the ISF DATE uniform layout.
// TODO(Variables) Should we store this as a proper date type (e.g. chrono::NaiveDateTime) and only
// convert to vec4 when passing to shaders? Or is it handy to keep the same vec4 format
// on both CPU and GPU?
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DateData(pub glam::Vec4);

impl DateData {
    pub const ZERO: Self = Self(glam::Vec4::ZERO);
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DateMetadata {
    /// When true, the Runtime overwrites this variable each frame with the real wall clock.
    /// Set to false to use a fixed value (e.g. in tests).
    pub auto_update: bool,
}

impl Default for DateMetadata {
    fn default() -> Self {
        Self { auto_update: true }
    }
}
