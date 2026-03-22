use super::variable::Variable;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Blackboard {
    variables: HashMap<String, Variable>,
}
impl Blackboard {
    pub fn get(&self, name: impl AsRef<str>) -> Option<&Variable> {
        self.variables.get(name.as_ref())
    }
    pub fn get_mut(&mut self, name: impl AsRef<str>) -> Option<&mut Variable> {
        self.variables.get_mut(name.as_ref())
    }
    pub fn set(&mut self, name: String, mut value: Variable) {
        // TODO shouldn't pass a whole variable here, we don't want to re-set metadata and version number
        let new_version = self
            .variables
            .get(&name)
            .map(|old| old.version + 1)
            .unwrap_or(1);
        value.version = new_version;
        self.variables.insert(name, value);
    }

    /// Returns the version of a variable (0 if not found).
    pub fn version(&self, name: &str) -> u64 {
        self.variables.get(name).map(|v| v.version).unwrap_or(0)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Variable)> {
        self.variables.iter()
    }

    /// Increments a variable's version in-place.
    /// Use after mutating a variable via `get_mut()`.
    pub fn bump_version(&mut self, name: &str) {
        if let Some(variable) = self.variables.get_mut(name) {
            variable.version += 1;
        }
    }
}
