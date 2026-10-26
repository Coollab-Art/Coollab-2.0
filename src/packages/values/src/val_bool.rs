use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, schemars::JsonSchema)]
pub struct BoolValue(pub bool);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BoolMetadata {
    pub default: bool,
    pub identity: Option<bool>,
}

impl BoolMetadata {
    pub fn default_value(&self) -> BoolValue {
        BoolValue(self.default)
    }
}

#[allow(clippy::derivable_impls)]
impl Default for BoolMetadata {
    fn default() -> Self {
        Self {
            default: false,
            identity: None,
        }
    }
}
