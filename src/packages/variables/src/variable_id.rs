use serde::{Deserialize, Serialize};
use std::borrow::Borrow;

/// Owned variable identifier (like PathBuf for paths).
#[derive(Debug, Clone, Hash, Eq, PartialEq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct VariableId(pub String);

impl VariableId {
    /// The standard human-readable ID with a deterministic suffix
    /// (`{display_name}@{hash(scope, name)}`), so IDs are stable across
    /// recompilations - saved projects restore values by ID. See
    /// `64-Project Save-Load.md`.
    pub fn stable(display_name: &str, scope: &str, name: &str) -> Self {
        Self(format!(
            "{display_name}@{}",
            utils::format_base36(utils::stable_hash_two_strings(scope, name))
        ))
    }
}

/// Borrowed variable identifier (like Path for paths). Zero-cost to create from `&str`.
#[derive(Debug, Hash, Eq, PartialEq)]
#[repr(transparent)]
pub struct VariableIdRef(str);

impl VariableIdRef {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn new(s: &str) -> &Self {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// The whole point of the `VariableId` / `VariableIdRef` pair is that a
    /// `HashMap<VariableId, _>` can be queried with a `&VariableIdRef` (zero
    /// alloc). This depends on `Borrow<VariableIdRef> + Hash + Eq` matching
    /// between the owned and borrowed types; a wrong `Hash`/`Eq` impl on the
    /// `#[repr(transparent)]` wrapper would silently make lookups miss.
    #[test]
    fn hashmap_lookup_with_borrowed_key_matches_owned_insert() {
        let mut map: HashMap<VariableId, i32> = HashMap::new();
        map.insert(VariableId("alpha".to_owned()), 1);
        assert_eq!(map.get(VariableIdRef::new("alpha")), Some(&1));
        assert!(!map.contains_key(VariableIdRef::new("missing")));
    }
}
