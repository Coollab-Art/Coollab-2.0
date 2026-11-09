//! What a simulation keeps of the one it replaces when its graph recompiles:
//! its states, found again by the call they belong to.

use super::state::{CallLink, CallPath, CallSite, SimulationState};
use crate::graph::StateStore;
use crate::operations::{FunctionId, Module};
use crate::prelude::*;
use std::mem::discriminant;
use std::sync::PoisonError;

impl SimulationState {
    /// Takes from `previous`, the state of a simulation of `previous_module`,
    /// what this one, of `module` and not stepped yet, still has a place
    /// for. A state's call is found again by walking its path through
    /// `module`, so the state of a removed node finds no call, and is
    /// dropped.
    pub(crate) fn carry_over(
        &mut self,
        previous: SimulationState,
        previous_module: &Module,
        module: &Module,
    ) -> Result<()> {
        if self.step_count != 0 {
            return Err(internal_error!(
                "a simulation already stepped took the state of another"
            ));
        }
        let mut resolver = CallPathResolver::new(previous_module, module);
        // A state is kept where its call still is and still declares it of
        // the same data type, trimmed to its new depth.
        self.states =
            StateStore::carried_over(previous.states, previous.step_count, |path, id| {
                let Some(resolved) = resolver.resolve(path)? else {
                    return Ok(None);
                };
                let (Some(previous_declaration), Some(declaration)) = (
                    previous_module.function(resolved.previous)?.states.get(&id),
                    module.function(resolved.current)?.states.get(&id),
                ) else {
                    return Ok(None);
                };
                Ok((previous_declaration.data_type == declaration.data_type)
                    .then_some(declaration.history_depth))
            })?;
        // A switcher's selection, where a switcher still is.
        for ((path, op), switcher) in previous.switchers {
            let Some(resolved) = resolver.resolve(&path)? else {
                continue;
            };
            if let Some(Operation::Switcher(_)) =
                module.function(resolved.current)?.operations.get(op.0)
            {
                self.switchers.insert((path, op), switcher.carried_over());
            }
        }
        // A load in flight goes on. The calls' memories (the code changed),
        // the ops' own states (a video decoder reopens) and the working set
        // are left behind, and `instance` stays this one's.
        self.jobs
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(
                previous
                    .jobs
                    .into_inner()
                    .unwrap_or_else(PoisonError::into_inner),
            );
        self.step_count = previous.step_count;
        Ok(())
    }
}

/// The function a call path runs in the previous module and in the new one,
/// found by walking its route through both.
struct CallPathResolver<'a> {
    previous: &'a Module,
    current: &'a Module,
    resolved: HashMap<CallPath, Option<ResolvedCall>>,
}

#[derive(Debug, Clone, Copy)]
struct ResolvedCall {
    previous: FunctionId,
    current: FunctionId,
}

impl<'a> CallPathResolver<'a> {
    fn new(previous: &'a Module, current: &'a Module) -> Self {
        Self {
            previous,
            current,
            resolved: HashMap::new(),
        }
    }

    /// `None` when the new module makes no such call.
    fn resolve(&mut self, path: &CallPath) -> Result<Option<ResolvedCall>> {
        let Some(link) = path.last_link() else {
            return Ok(Some(ResolvedCall {
                previous: self.previous.entry(),
                current: self.current.entry(),
            }));
        };
        if let Some(resolved) = self.resolved.get(path) {
            return Ok(*resolved);
        }
        let resolved = match self.resolve(&link.caller)? {
            Some(caller) => self.resolve_link(caller, link)?,
            None => None,
        };
        self.resolved.insert(path.clone(), resolved);
        Ok(resolved)
    }

    /// What the call `link` makes from `caller` runs, `None` when the new
    /// caller makes no such call: no op at its site, or an op of another
    /// kind there (a call site by index now holding a different op).
    fn resolve_link(&self, caller: ResolvedCall, link: &CallLink) -> Result<Option<ResolvedCall>> {
        let previous_caller = self.previous.function(caller.previous)?;
        let current_caller = self.current.function(caller.current)?;
        let (Some(previous_op), Some(current_op)) = (
            operation_at(link.site, previous_caller),
            operation_at(link.site, current_caller),
        ) else {
            return Ok(None);
        };
        if discriminant(previous_op) != discriminant(current_op) {
            return Ok(None);
        }
        let previous = previous_op
            .call_slots(previous_caller)?
            .function_at(link.slot);
        let current = current_op
            .call_slots(current_caller)?
            .function_at(link.slot);
        Ok(previous
            .zip(current)
            .map(|(previous, current)| ResolvedCall { previous, current }))
    }
}

fn operation_at(site: CallSite, function: &Function) -> Option<&Operation> {
    function.operations.get(site.op_in(function)?.0)
}
