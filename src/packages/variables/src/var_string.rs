use serde::{Deserialize, Serialize};

/// Free-text string. A filesystem path is a separate `Variable::Path` (it owns
/// canonicalization), so this is plain text - labels, OSC strings, shader defines.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct StringData(pub String);

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct StringMetadata {
    pub default: String,
}
