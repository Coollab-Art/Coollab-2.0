use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A filesystem path variable value. A relative one is relative to the root
/// the runtime is given (`Runtime::set_files_root`), never to the working
/// directory.
///
/// WARNING: equality is by the *as-entered* path, NOT "points to the same
/// file". Two spellings of one file (`foo.png` vs `./foo.png` vs a symlink)
/// compare UNEQUAL here. That's deliberate: `Eq`/`Hash` must be pure, cheap,
/// total, and stable, but resolving a path is filesystem I/O - fallible (the
/// file may not exist) and time-varying (it can appear/vanish), so basing
/// equality on it would make `==`/`hash()` do a syscall and flip over time,
/// corrupting any HashMap key or the `version()` cache that hashes a `Source`.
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

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct PathMetadata {
    pub default: PathBuf,
}

impl PathMetadata {
    pub fn default_value(&self) -> PathValue {
        PathValue::new(self.default.clone())
    }
}
