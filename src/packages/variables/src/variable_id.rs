use serde::{Deserialize, Serialize};
use std::borrow::Borrow;

/// Owned variable identifier (like PathBuf for paths).
#[derive(Debug, Clone, Hash, Eq, PartialEq, Serialize, Deserialize)]
pub struct VariableId(pub String);

/// Borrowed variable identifier (like Path for paths). Zero-cost to create from `&str`.
#[derive(Debug, Hash, Eq, PartialEq)]
#[repr(transparent)]
pub struct VariableIdRef(str);

impl VariableIdRef {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn new<'a>(s: &'a str) -> &'a Self {
        // SAFETY: VariableIdRef is #[repr(transparent)] over str
        unsafe { &*(s as *const str as *const VariableIdRef) }
    }
}

impl std::fmt::Display for VariableIdRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", &self.0)
    }
}

impl ToOwned for VariableIdRef {
    type Owned = VariableId;
    fn to_owned(&self) -> VariableId {
        VariableId(self.0.to_owned())
    }
}

impl std::ops::Deref for VariableId {
    type Target = VariableIdRef;
    fn deref(&self) -> &VariableIdRef {
        VariableIdRef::new(&self.0)
    }
}

impl Borrow<VariableIdRef> for VariableId {
    fn borrow(&self) -> &VariableIdRef {
        self
    }
}

impl std::fmt::Display for VariableId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}
