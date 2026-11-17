use serde::{Deserialize, Serialize};

// TODO(Values) Cloning a StringValue (and PathValue) heap-allocates, unlike the
// Arc-backed Data variants. Fine while strings/paths are small, but if large
// ones ever flow between operations, switch to a copy-on-write representation
// (e.g. Arc<str>) so Value/Data clones stay cheap.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct StringValue(pub String);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct StringMetadata {
    pub default: String,
}

impl StringMetadata {
    pub fn default_value(&self) -> StringValue {
        StringValue(self.default.clone())
    }
}
