use serde::{Deserialize, Serialize};

// TODO(Values) Cloning a TextValue (and PathValue) heap-allocates, unlike the
// Arc-backed Data variants. Fine while strings/paths are small, but if large
// ones ever flow between operations, switch to a copy-on-write representation
// (e.g. Arc<str>) so Value/Data clones stay cheap.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct TextValue(pub String);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default, schemars::JsonSchema)]
pub struct TextMetadata {
    pub default: String,
}

impl TextMetadata {
    pub fn default_value(&self) -> TextValue {
        TextValue(self.default.clone())
    }
}
