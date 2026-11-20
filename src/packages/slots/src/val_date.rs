use serde::{Deserialize, Serialize};

/// Stored as a vec4: (year, month, day, seconds_since_midnight).
/// Matches the ISF DATE uniform layout.
// TODO(Values) Should we store this as a proper date type (e.g. chrono::NaiveDateTime) and only
// convert to vec4 when passing to shaders? Or is it handy to keep the same vec4 format
// on both CPU and GPU?
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct DateValue(#[schemars(with = "[f64; 4]")] pub glam::DVec4);

impl DateValue {
    pub const ZERO: Self = Self(glam::DVec4::ZERO);
}

// No field left; kept so `ValueMetadata` has a variant for every value.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default, schemars::JsonSchema)]
pub struct DateMetadata {}

impl DateMetadata {
    pub fn default_value(&self) -> DateValue {
        DateValue::ZERO
    }
}
