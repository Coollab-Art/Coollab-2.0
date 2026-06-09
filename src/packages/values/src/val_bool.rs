use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BoolValue(pub bool);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BoolMetadata {
    pub default: bool,
    pub identity: Option<bool>,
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
