// See `Variable System Refactor.md`
use super::variable::Variable;
use super::variable_id::{VariableId, VariableIdRef};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub trait VariableStore {
    fn get(&self, id: &VariableIdRef) -> Option<&Variable>;
    fn get_mut(&mut self, id: &VariableIdRef) -> Option<&mut Variable>;
    /// Register a new variable (will assert if you accidentally replace an existing variable)
    fn register(&mut self, id: VariableId, variable: Variable);
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Blackboard {
    variables: HashMap<VariableId, Variable>,
}

impl VariableStore for Blackboard {
    fn get(&self, id: &VariableIdRef) -> Option<&Variable> {
        self.variables.get(id)
    }
    fn get_mut(&mut self, id: &VariableIdRef) -> Option<&mut Variable> {
        self.variables.get_mut(id)
    }
    fn register(&mut self, id: VariableId, variable: Variable) {
        debug_assert!(
            !self.variables.contains_key(&id),
            "Variable '{id}' already exists in the Blackboard"
        );
        self.variables.insert(id, variable);
    }
}

impl Blackboard {
    pub fn iter(&self) -> impl Iterator<Item = (&VariableId, &Variable)> {
        self.variables.iter()
    }

    /// Remove variables that don't match a predicate.
    pub fn retain(&mut self, f: impl Fn(&VariableId, &Variable) -> bool) {
        self.variables.retain(|id, var| f(id, var));
    }

    /// Remove all non-system variables (those not starting with "/Exposed/").
    pub fn clear_non_system_variables(&mut self) {
        self.retain(|id, _| id.0.starts_with("/Exposed/"));
    }
}
