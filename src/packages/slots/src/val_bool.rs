use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct BoolValue(pub bool);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, schemars::JsonSchema)]
pub struct BoolMetadata {
    pub default: bool,
    pub identity: Option<bool>,
}

impl BoolMetadata {
    pub fn default_value(&self) -> BoolValue {
        BoolValue(self.default)
    }
}

#[expect(
    clippy::derivable_impls,
    reason = "an explicit `impl Default` documents each default as a design choice"
)]
impl Default for BoolMetadata {
    fn default() -> Self {
        Self {
            default: false,
            identity: None,
        }
    }
}
