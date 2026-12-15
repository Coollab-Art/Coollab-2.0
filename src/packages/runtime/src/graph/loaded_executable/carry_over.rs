//! What a simulation keeps of the one it replaces when its graph recompiles:
//! its states, found again by the call they belong to.

use super::state::{CallLink, CallPath, CallingOp, SimulationState};
use crate::graph::StateStore;
use crate::operations::{CallRate, DataFunctionId, Executable};
use crate::prelude::*;
use std::mem::discriminant;
use utils::ignore_poison;

impl SimulationState {
    /// Takes from `previous`, the state of a simulation of
    /// `previous_executable`, what this one, of `executable` and not stepped
    /// yet, still has a place for. A state's call is found again by walking
    /// its path through `executable`, so the state of a removed UiNode finds no call, and is
    /// dropped.
    pub(crate) fn carry_over(
        &mut self,
        previous: SimulationState,
        previous_executable: &Executable,
        executable: &Executable,
    ) -> Result<()> {
        if self.step_count != 0 {
            return Err(internal_error!(
                "a simulation already stepped took the state of another"
            ));
        }
        let mut resolver = CallPathResolver::new(previous_executable, executable);
        // A call's steps, where the call still is: its states' pasts are
        // counted in them, and the ticks of one still at a fixed rate
        // scheduled with them.
        for (path, steps) in &previous.call_steps {
            if let Some(resolved) = resolver.resolve(path)? {
                self.call_steps
                    .insert(path.clone(), steps.carried_over(resolved.rate));
            }
        }
        // A state is kept where its call still is and still declares it of
        // the same data type, trimmed to its new depth.
        let previous_steps = &previous.call_steps;
        let steps_of = |path: &CallPath| previous_steps.get(path).map_or(0, |steps| steps.count);
        self.states = StateStore::carried_over(previous.states, steps_of, |path, id| {
            let Some(resolved) = resolver.resolve(path)? else {
                return Ok(None);
            };
            let (Some(previous_declaration), Some(declaration)) = (
                previous_executable
                    .function(resolved.previous)?
                    .code
                    .states
                    .get(&id),
                executable.function(resolved.current)?.code.states.get(&id),
            ) else {
                return Ok(None);
            };
            Ok((previous_declaration.data_type == declaration.data_type)
                .then_some(declaration.history_depth))
        })?;
        // What a switcher shows, where a switcher still is, found by its site.
        for ((path, calling_op), switcher) in previous.switchers {
            let Some(resolved) = resolver.resolve(&path)? else {
                continue;
            };
            let function = executable.function(resolved.current)?;
            let found = (calling_op.op_in(function))
                .and_then(|op| function.code.operations.get(op.0));
            if let Some(Operation::Switcher(op)) = found {
                let carried = switcher.carried_over(op.columns.len());
                self.switchers.insert((path, calling_op), carried);
            }
        }
        // A load in flight goes on. The calls' memories (the code changed),
        // the ops' own states (a video decoder reopens, and seeks to where
        // it was) and the working set
        // are left behind.
        ignore_poison(self.jobs.get_mut()).extend(ignore_poison(previous.jobs.into_inner()));
        self.step_count = previous.step_count;
        self.step_generation = previous.step_generation;
        self.generations_begun = previous.generations_begun;
        Ok(())
    }
}

/// The function a call path runs in the previous executable and in the new one,
/// found by walking its route through both.
struct CallPathResolver<'a> {
    previous: &'a Executable,
    current: &'a Executable,
    resolved: HashMap<CallPath, Option<ResolvedCall<'a>>>,
}

#[derive(Debug, Clone, Copy)]
struct ResolvedCall<'a> {
    previous: DataFunctionId,
    current: DataFunctionId,
    /// The rate it is made at in the new executable: `None` for the entry, and
    /// for a call no `OpCall` makes.
    rate: Option<&'a CallRate>,
}

impl<'a> CallPathResolver<'a> {
    fn new(previous: &'a Executable, current: &'a Executable) -> Self {
        Self {
            previous,
            current,
            resolved: HashMap::new(),
        }
    }

    /// `None` when the new executable makes no such call.
    fn resolve(&mut self, path: &CallPath) -> Result<Option<ResolvedCall<'a>>> {
        let Some(link) = path.last_link() else {
            return Ok(Some(ResolvedCall {
                previous: self.previous.entry(),
                current: self.current.entry(),
                rate: None,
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
    fn resolve_link(
        &self,
        caller: ResolvedCall<'a>,
        link: &CallLink,
    ) -> Result<Option<ResolvedCall<'a>>> {
        let previous_caller = self.previous.function(caller.previous)?;
        let current_caller: &'a DataFunction = self.current.function(caller.current)?;
        let (Some(previous_op), Some(current_op)) = (
            operation_at(&link.calling_op, previous_caller),
            operation_at(&link.calling_op, current_caller),
        ) else {
            return Ok(None);
        };
        if discriminant(previous_op) != discriminant(current_op) {
            return Ok(None);
        }
        let previous = previous_op
            .callees(&previous_caller.code)?
            .function_at(link.callee);
        let current = current_op
            .callees(&current_caller.code)?
            .function_at(link.callee);
        let rate = match current_op {
            Operation::Call(call) => Some(&call.rate),
            _ => None,
        };
        Ok(previous
            .zip(current)
            .map(|(previous, current)| ResolvedCall {
                previous,
                current,
                rate,
            }))
    }
}

fn operation_at<'f>(calling_op: &CallingOp, function: &'f DataFunction) -> Option<&'f Operation> {
    function.code.operations.get(calling_op.op_in(function)?.0)
}
