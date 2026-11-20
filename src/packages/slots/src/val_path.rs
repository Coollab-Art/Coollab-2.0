use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A filesystem path variable value. A relative one is relative to the root
/// the runtime is given (`Runtime::set_files_root`), never to the working
/// directory.
///
/// Equal by its spelling, not by the file it points to: resolving it would be
/// I/O that fails and changes over time, which `Eq` and `Hash` must not do.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(from = "PathBuf", into = "PathBuf")]
pub struct PathValue {
    raw: PathBuf,
}

impl PathValue {
    pub fn new(raw: impl Into<PathBuf>) -> Self {
        Self { raw: raw.into() }
    }

    /// The path exactly as entered: what to show the user (their spelling, not
    /// a resolved symlink) and what to hash.
    pub fn raw(&self) -> &Path {
        &self.raw
    }
}

impl From<PathBuf> for PathValue {
    fn from(raw: PathBuf) -> Self {
        Self::new(raw)
    }
}
impl From<PathValue> for PathBuf {
    fn from(data: PathValue) -> Self {
        data.raw
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default, schemars::JsonSchema)]
pub struct PathMetadata {
    pub default: PathBuf,
}

impl PathMetadata {
    pub fn default_value(&self) -> PathValue {
        PathValue::new(self.default.clone())
    }
}
