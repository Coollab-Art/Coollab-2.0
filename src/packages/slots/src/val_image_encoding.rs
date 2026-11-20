use crate::Encoding;
use serde::{Deserialize, Serialize};

/// How an image is encoded, as a value: what a driver asks of a root's
/// output at each render (`InheritedRole::OutputEncoding`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ImageEncodingValue(#[schemars(with = "serde_json::Value")] pub Encoding);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct ImageEncodingMetadata {
    #[schemars(with = "serde_json::Value")]
    pub default: Encoding,
}

impl ImageEncodingMetadata {
    pub fn default_value(&self) -> ImageEncodingValue {
        ImageEncodingValue(self.default)
    }
}

impl Default for ImageEncodingMetadata {
    fn default() -> Self {
        Self {
            default: Encoding::SRGB_U8_STRAIGHT,
        }
    }
}
