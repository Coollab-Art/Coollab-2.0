use crate::val_color::ColorValue;
use serde::{Deserialize, Serialize};

/// A colour in [0, 1], sRGB with straight alpha like a `ColorValue`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, schemars::JsonSchema)]
pub struct SdrColorValue(pub ColorValue);
