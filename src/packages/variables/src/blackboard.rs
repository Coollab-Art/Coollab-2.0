// See `53-Variable System Refactor.md`
use super::variable::NamedVariable;
use super::variable_id::{VariableId, VariableIdRef};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Read/write access to a set of named variables. Implemented by `Blackboard`
/// (the per-app variable store) and any other variable container the runtime
/// needs to interact with (e.g. internal-variable scopes). Used as `&dyn
/// VariableStore` so the runtime stays agnostic of which app owns the data —
/// see `53-Variable System Refactor.md`.
pub trait VariableStore {
    fn get(&self, id: &VariableIdRef) -> Option<&NamedVariable>;
    fn get_mut(&mut self, id: &VariableIdRef) -> Option<&mut NamedVariable>;
    /// Register a new variable (will assert if you accidentally replace an existing variable)
    fn register(&mut self, id: VariableId, variable: NamedVariable);
    /// Visit every variable mutably.
    // TODO(Variables): the `dyn` constraint forces this callback style and blocks returning
    // `impl Iterator`. The trait may only be needed because the Dioxus non-immediate GUI wraps
    // things in signals - if that wrapping goes away, consider making this generic or using
    // `Blackboard` directly so callers get real iterators back.
    fn for_each_mut(&mut self, f: &mut dyn FnMut(&VariableId, &mut NamedVariable));
}

/// The app-level variable store: a flat `VariableId -> NamedVariable` map
/// shared between UI, runtime, MIDI, OSC, project save/load, etc. Variables
/// whose ID starts with `/Exposed/` are considered system variables and are
/// preserved by `clear_non_system_variables()`.
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Blackboard {
    variables: HashMap<VariableId, NamedVariable>,
}

impl VariableStore for Blackboard {
    fn get(&self, id: &VariableIdRef) -> Option<&NamedVariable> {
        self.variables.get(id)
    }
    fn get_mut(&mut self, id: &VariableIdRef) -> Option<&mut NamedVariable> {
        self.variables.get_mut(id)
    }
    fn register(&mut self, id: VariableId, variable: NamedVariable) {
        debug_assert!(
            !self.variables.contains_key(&id),
            "Variable '{id}' already exists in the Blackboard"
        );
        self.variables.insert(id, variable);
    }
    fn for_each_mut(&mut self, f: &mut dyn FnMut(&VariableId, &mut NamedVariable)) {
        for (id, var) in &mut self.variables {
            f(id, var);
        }
    }
}

impl Blackboard {
    pub fn iter(&self) -> impl Iterator<Item = (&VariableId, &NamedVariable)> {
        self.variables.iter()
    }

    /// Remove variables that don't match a predicate.
    pub fn retain(&mut self, f: impl Fn(&VariableId, &NamedVariable) -> bool) {
        self.variables.retain(|id, var| f(id, var));
    }

    /// Remove all non-system variables (those not starting with "/Exposed/").
    pub fn clear_non_system_variables(&mut self) {
        self.retain(|id, _| id.0.starts_with("/Exposed/"));
    }

    /// Restore variable values from a saved blackboard snapshot. See `64-Project Save-Load.md`.
    /// Only updates variables that exist in both `self` and `saved` (by ID).
    pub fn restore_values_from(&mut self, saved: &Blackboard) {
        for (id, saved_variable) in &saved.variables {
            if let Some(current_variable) = self.variables.get_mut(id) {
                *current_variable = saved_variable.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::var_float::{FloatData, FloatMetadata};
    use crate::variable::{NamedVariable, Variable};

    fn make_var(value: f32, name: &str) -> NamedVariable {
        NamedVariable {
            name: name.to_owned(),
            variable: Variable::Float(FloatData(value), FloatMetadata::default()),
        }
    }

    fn float_value(named: &NamedVariable) -> f32 {
        match &named.variable {
            Variable::Float(data, _) => data.0,
            _ => unreachable!(),
        }
    }

    #[test]
    fn clear_non_system_keeps_only_exposed_prefix() {
        let mut bb = Blackboard::default();
        bb.register(
            VariableId("/Exposed/Width".to_owned()),
            make_var(1920.0, "Width"),
        );
        bb.register(VariableId("internal/foo".to_owned()), make_var(1.0, "foo"));
        bb.register(VariableId("regular".to_owned()), make_var(2.0, "regular"));

        bb.clear_non_system_variables();

        assert!(bb.get(VariableIdRef::new("/Exposed/Width")).is_some());
        assert!(bb.get(VariableIdRef::new("internal/foo")).is_none());
        assert!(bb.get(VariableIdRef::new("regular")).is_none());
    }

    #[test]
    fn restore_values_only_touches_matching_ids() {
        let mut current = Blackboard::default();
        current.register(VariableId("kept".to_owned()), make_var(0.0, "kept"));
        current.register(
            VariableId("untouched".to_owned()),
            make_var(7.0, "untouched"),
        );

        let mut saved = Blackboard::default();
        saved.register(VariableId("kept".to_owned()), make_var(42.0, "kept"));
        saved.register(VariableId("only_in_saved".to_owned()), make_var(100.0, "x"));

        current.restore_values_from(&saved);

        assert_eq!(
            float_value(current.get(VariableIdRef::new("kept")).unwrap()),
            42.0
        );
        assert_eq!(
            float_value(current.get(VariableIdRef::new("untouched")).unwrap()),
            7.0
        );
        // IDs that didn't exist in `current` are NOT added (restore, not merge).
        assert!(current.get(VariableIdRef::new("only_in_saved")).is_none());
    }
}
