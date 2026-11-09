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
    pub output: Option<FunctionOutput>,
    /// The blackboard variables **this function** declares
    pub variables: Vec<(VariableId, NamedVariable)>,
    /// The states its `StateRead`s and `StateWrite`s reach, each declared
    /// once (`227-State Node.md`).
    pub states: BTreeMap<StateId, StateDeclaration>,
}

/// What a function returns: the pin holding it, and its data type, which a
/// call checks its argument types and its own against.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FunctionOutput {
    pub from: OutputPinRef,
    pub data_type: DataType,
}

#[cfg(test)]
impl FunctionOutput {
    /// For a function a test builds by hand: only codegen reads an output's
    /// data type, never the runtime, so any one serves.
    pub(crate) fn untyped(from: OutputPinRef) -> Self {
        Self {
            from,
            data_type: DataType::Image,
        }
    }
}

/// The code: operations, sources, output and states, how each op's pins
/// are wired and the node placing each call - which an op's key leaves out
/// but which tell two functions apart. Not `variables`, which declare how the app seeds its store; a
/// variable's value enters a cache key when a `Source::Variable` is read.
impl std::hash::Hash for Function {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        let Function {
            operations,
            sources,
            output,
            variables: _,
            states,
        } = self;
        operations.hash(hasher);
        sources.hash(hasher);
        output.hash(hasher);
        states.hash(hasher);
        for operation in operations {
            operation.inputs().hash(hasher);
            if let Operation::Call(call) = operation {
                call.placed_by.hash(hasher);
            }
        }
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

    /// The pin holding the function's result.
    pub fn output_pin(&self) -> Option<OutputPinRef> {
        self.output.as_ref().map(|output| output.from)
    }

    /// Label of the operation producing this function's output, if any.
    pub fn output_label(&self) -> Option<&str> {
        match self.output_pin()? {
            OutputPinRef::Operation { op, .. } => self.operations.get(op.0)?.user_label(),
            OutputPinRef::Source(_) => None,
        }
    }

    pub fn state(&self, id: StateId) -> Result<&StateDeclaration> {
        self.states
            .get(&id)
            .with_internal_context(|| format!("the function declares no state {id:?}"))
    }

    /// What the call slots of its op `op` run.
    pub fn call_slots(&self, op: OpIndex) -> Result<CallSlots> {
        self.operations
            .get(op.0)
            .with_internal_context(|| format!("the function has no op {op:?}"))?
            .call_slots(self)
    }

    /// Every function this one calls: its ops' call slots' and each state's
    /// initial.
    pub fn callees(&self) -> Result<Vec<FunctionId>> {
        let mut callees = Vec::new();
        for operation in &self.operations {
            callees.extend(operation.call_slots(self)?.functions());
        }
        callees.extend(self.states.values().map(|state| state.initial));
        Ok(callees)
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
