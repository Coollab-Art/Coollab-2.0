//! `Module`: what the compiler emits and the runtime runs - a set of
//! functions addressed by their content, one of them the entry. A function
//! never nests another: an op that runs one (a switcher's scene, a frame
//! history's fallback, a per-channel body) calls it by id through the
//! executor. See `222-Flat Module.md`.

use crate::graph::Key;
use crate::operations::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;
use utils::{Result, internal_error};
use variables::prelude::{NamedVariable, VariableId};

/// A function by its content: the same code is one function wherever it
/// comes from, and two functions with the same id are the same code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FunctionId(Key);

/// The code a simulation runs. Every function a function calls is in it: a
/// call cannot dangle (`add`).
#[derive(Debug, Clone)]
pub struct Module {
    functions: HashMap<FunctionId, Arc<RtFunctionDesc>>,
    entry: FunctionId,
    entry_function: Arc<RtFunctionDesc>,
}

impl Module {
    /// A module of `entry` and the functions `callees` already gathered.
    pub fn new(callees: ModuleBuilder, entry: RtFunctionDesc) -> Result<Self> {
        let mut builder = callees;
        let entry = builder.add(entry)?;
        let entry_function = builder.functions[&entry].clone();
        Ok(Self {
            functions: builder.functions,
            entry,
            entry_function,
        })
    }

    pub fn entry(&self) -> FunctionId {
        self.entry
    }

    pub fn entry_function(&self) -> &Arc<RtFunctionDesc> {
        &self.entry_function
    }

    pub fn function(&self, id: FunctionId) -> Result<&Arc<RtFunctionDesc>> {
        self.functions
            .get(&id)
            .ok_or_else(|| internal_error!("the module has no function {id:?}"))
    }

    pub fn functions(&self) -> impl Iterator<Item = (FunctionId, &Arc<RtFunctionDesc>)> {
        self.functions.iter().map(|(id, function)| (*id, function))
    }

    /// The longest audio buffer any function reads: what a simulation of the
    /// module leases from the audio input.
    pub fn max_audio_input_duration(&self) -> Option<std::time::Duration> {
        self.functions
            .values()
            .flat_map(|function| function.operations.iter())
            .filter_map(OperationDesc::audio_input_duration)
            .max()
    }

    /// Every variable the module's functions declare - what the app seeds
    /// the blackboard from.
    pub fn all_variables(&self) -> Vec<&(VariableId, NamedVariable)> {
        self.functions
            .values()
            .flat_map(|function| function.variables.iter())
            .collect()
    }

    /// The variables `id` and every function it calls declare: a scene's own,
    /// which a switcher resets when it enters it.
    pub fn variables_of(&self, id: FunctionId) -> Vec<VariableId> {
        let mut variables = Vec::new();
        let mut to_visit = vec![id];
        let mut visited = Vec::new();
        while let Some(id) = to_visit.pop() {
            if visited.contains(&id) {
                continue;
            }
            visited.push(id);
            let Some(function) = self.functions.get(&id) else {
                continue;
            };
            variables.extend(function.variables.iter().map(|(id, _)| id.clone()));
            for operation in &function.operations {
                to_visit.extend(operation.called_functions());
            }
        }
        variables
    }
}

/// The functions of a module being built: a function is added only once
/// every function it calls is, so a module can never call a missing one.
#[derive(Debug, Default)]
pub struct ModuleBuilder {
    functions: HashMap<FunctionId, Arc<RtFunctionDesc>>,
}

impl ModuleBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `function`, by its content: adding the same code twice adds it
    /// once.
    pub fn add(&mut self, function: RtFunctionDesc) -> Result<FunctionId> {
        for operation in &function.operations {
            for callee in operation.called_functions() {
                if !self.functions.contains_key(&callee) {
                    return Err(internal_error!(
                        "a function calls {callee:?}, which was not added before it (compiler bug)"
                    ));
                }
            }
        }
        let id = FunctionId(Key::of(&function));
        self.functions.entry(id).or_insert_with(|| Arc::new(function));
        Ok(id)
    }
}
