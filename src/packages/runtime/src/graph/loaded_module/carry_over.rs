//! What a simulation keeps of the one it replaces when its graph recompiles:
//! its states, found again by the call they belong to.

use super::state::{CallOrigin, CallPath, SimulationState};
use crate::graph::StateStore;
use crate::operations::{FunctionId, Module};
use crate::prelude::*;
use std::sync::PoisonError;

impl SimulationState {
    /// Takes from `previous`, the state of a simulation of `previous_module`,
    /// what this one, of `module` and not stepped yet, still has a place for:
    /// the step count; each state whose call the new module still makes, and
    /// still declares of the same data type, trimmed to its new depth; a
    /// switcher's state where a switcher still is; the jobs it held, so a
    /// load in flight goes on. A call is found again by how it was made - its
    /// caller's call, its site, its slot - so the state of a removed node
    /// finds no call, and is dropped. The calls' memories (the code changed),
    /// the ops' own states (a video decoder reopens) and the working set are
    /// dropped, and `instance` stays this one's.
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
        let mut before = FunctionsAt::new(previous_module, &previous.call_origins);
        let mut now = FunctionsAt::new(module, &previous.call_origins);
        self.states = StateStore::carried_over(previous.states, previous.step_count, |path, id| {
            let (Some(before), Some(now)) = (before.function_at(path)?, now.function_at(path)?)
            else {
                return Ok(None);
            };
            let (Some(written), Some(declared)) = (
                previous_module.function(before)?.states.get(&id),
                module.function(now)?.states.get(&id),
            ) else {
                return Ok(None);
            };
            Ok((written.data_type == declared.data_type).then_some(declared.history_depth))
        })?;
        for ((path, op), switcher) in previous.switchers {
            let Some(function) = now.function_at(path)? else {
                continue;
            };
            if let Some(Operation::Switcher(_)) = module.function(function)?.operations.get(op.0) {
                self.switchers.insert((path, op), switcher);
            }
        }
        // Kept for the next recompile: a state in a call no step of this
        // simulation makes - a switcher's hidden scene - is found again by it.
        for (path, origin) in &previous.call_origins {
            if now.function_at(*path)?.is_some() {
                self.call_origins.insert(*path, *origin);
            }
        }
        self.jobs
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(previous.jobs.into_inner().unwrap_or_else(PoisonError::into_inner));
        self.step_count = previous.step_count;
        Ok(())
    }
}

/// Which function each call path runs in `module`, found from how the calls
/// were made.
struct FunctionsAt<'a> {
    module: &'a Module,
    origins: &'a HashMap<CallPath, CallOrigin>,
    known: HashMap<CallPath, Option<FunctionId>>,
}

impl<'a> FunctionsAt<'a> {
    fn new(module: &'a Module, origins: &'a HashMap<CallPath, CallOrigin>) -> Self {
        Self {
            module,
            origins,
            known: HashMap::new(),
        }
    }

    /// The function a call at `path` runs, `None` when `module` makes no
    /// such call.
    fn function_at(&mut self, path: CallPath) -> Result<Option<FunctionId>> {
        if path == CallPath::entry() {
            return Ok(Some(self.module.entry()));
        }
        if let Some(known) = self.known.get(&path) {
            return Ok(*known);
        }
        let found = match self.origins.get(&path).copied() {
            Some(origin) => match self.function_at(origin.parent)? {
                Some(caller) => {
                    let caller = self.module.function(caller)?;
                    origin
                        .site
                        .op_in(caller)
                        .and_then(|op| caller.callee_at(op, origin.slot))
                }
                None => None,
            },
            None => None,
        };
        self.known.insert(path, found);
        Ok(found)
    }
}
