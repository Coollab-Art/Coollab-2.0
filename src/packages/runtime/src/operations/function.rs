//! `Function`: one function of a `Module`, wgpu-free, flat and
//! topologically ordered. Operations are the executed/cached
//! sequence; sources are an unordered pool resolved on reference. A *gated*
//! container's body is its own compilation unit, a function of the module
//! the container calls by id. See `85-IrGraph and OpList.md` and
//! `222-Flat Module.md`.

use crate::operations::prelude::*;
use std::collections::BTreeMap;
use utils::{OptionExt, Result, internal_error};
use variables::prelude::{NamedVariable, VariableId};

#[derive(Debug, Clone, Default)]
pub struct Function {
    /// Operands before consumers: an op only reads ops before it, which the
    /// runtime verifies. Indexed by `OpIndex`.
    pub operations: Vec<Operation>,
    /// Unordered pool; resolved on reference, never executed. Indexed by `SourceIndex`.
    pub sources: Vec<Source>,
    /// The pin whose value is this function's result.
    pub output: Option<OutputPinRef>,
    /// The blackboard variables **this function** declares
    pub variables: Vec<(VariableId, NamedVariable)>,
    /// The states its `StateRead`s and `StateWrite`s reach, each declared
    /// once (`227-State Node.md`).
    pub states: BTreeMap<StateId, StateDeclaration>,
}

/// The code: operations, sources, output and states. Not `variables`, which
/// declare how the app seeds its store; a variable's value enters a cache
/// key when a `Source::Variable` is read.
impl std::hash::Hash for Function {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        self.operations.hash(hasher);
        self.sources.hash(hasher);
        self.output.hash(hasher);
        self.states.hash(hasher);
    }
}

impl Function {
    pub fn add_operation(&mut self, operation: Operation) -> OpIndex {
        let index = OpIndex(self.operations.len());
        self.operations.push(operation);
        index
    }

    pub fn add_source(&mut self, source: Source) -> SourceIndex {
        let index = SourceIndex(self.sources.len());
        self.sources.push(source);
        index
    }

    /// Label of the operation producing this function's output, if any.
    pub fn output_label(&self) -> Option<&str> {
        match self.output? {
            OutputPinRef::Operation { op, .. } => self.operations.get(op.0)?.user_label(),
            OutputPinRef::Source(_) => None,
        }
    }

    /// The declaration of the state `id`, which a module verifies every
    /// state op of the function has (`ModuleBuilder::add`).
    pub fn state(&self, id: StateId) -> Result<&StateDeclaration> {
        self.states
            .get(&id)
            .with_internal_context(|| format!("the function declares no state {id:?}"))
    }

    /// The functions `operation`, one of this function's, calls: a gated
    /// container's body, and a state read's initial, which the function
    /// declares rather than the op.
    pub fn functions_called_by(&self, operation: &Operation) -> Result<Vec<FunctionId>> {
        let mut called = operation.callees_named();
        if let Operation::StateRead(read) = operation {
            called.push(self.state(read.id)?.initial);
        }
        Ok(called)
    }

    /// Every function this one calls: its ops' and each state's initial.
    pub fn called_functions(&self) -> Vec<FunctionId> {
        self.operations
            .iter()
            .flat_map(Operation::callees_named)
            .chain(self.states.values().map(|state| state.initial))
            .collect()
    }

    /// Every state op reaches a state the function declares.
    pub(crate) fn verify_states_declared(&self) -> Result<()> {
        for operation in &self.operations {
            let id = match operation {
                Operation::StateRead(read) => read.id,
                Operation::StateWrite(write) => write.id,
                _ => continue,
            };
            if !self.states.contains_key(&id) {
                return Err(internal_error!(
                    "an op reaches the state {id:?}, which its function does not declare (compiler bug)"
                ));
            }
        }
        Ok(())
    }
}
