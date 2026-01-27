use super::variable::Variable;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Blackboard {
    variables: HashMap<String, Variable>,
}
impl Blackboard {
    pub fn new() -> Self {
        Default::default()
    }
    pub fn get(&self, name: impl AsRef<str>) -> Option<&Variable> {
        self.variables.get(name.as_ref())
    }
    pub fn get_mut(&mut self, name: impl AsRef<str>) -> Option<&mut Variable> {
        self.variables.get_mut(name.as_ref())
    }
    pub fn set(&mut self, name: String, value: Variable) {
        self.variables.insert(name, value);
    }
}
