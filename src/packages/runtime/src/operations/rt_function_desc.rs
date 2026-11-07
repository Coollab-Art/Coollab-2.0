//! `RtFunctionDesc`: one function of a `Module`, the compiler's wgpu-free,
//! flat, topologically-ordered output. Operations are the executed/cached
//! sequence; sources are an unordered pool resolved on reference. A *gated*
//! container's body is its own compilation unit, a function of the module
//! the container calls by id. See `85-IrGraph and OpList.md` and
//! `222-Flat Module.md`.

use crate::operations::prelude::*;
use variables::prelude::{NamedVariable, VariableId};

#[derive(Debug, Clone, Default)]
pub struct RtFunctionDesc {
    /// Operands before consumers: an op only reads ops before it, which the
    /// runtime verifies. Indexed by `OpIndex`.
    pub operations: Vec<OperationDesc>,
    /// Unordered pool; resolved on reference, never executed. Indexed by `SourceIndex`.
    pub sources: Vec<Source>,
    /// The pin whose value is this sequence's result.
    pub output: Option<OutputPinRef>,
    /// The blackboard variables **this unit** declares
    pub variables: Vec<(VariableId, NamedVariable)>,
}

/// The code: operations, sources and output. Not `variables`, which declare
/// how the app seeds its store; a variable's value enters a cache key when
/// a `Source::Variable` is read.
impl std::hash::Hash for RtFunctionDesc {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        self.operations.hash(hasher);
        self.sources.hash(hasher);
        self.output.hash(hasher);
    }
}

impl RtFunctionDesc {
    pub fn add_operation(&mut self, operation: OperationDesc) -> OpIndex {
        let index = OpIndex(self.operations.len());
        self.operations.push(operation);
        index
    }

    pub fn add_source(&mut self, source: Source) -> SourceIndex {
        let index = SourceIndex(self.sources.len());
        self.sources.push(source);
        index
    }

    /// Label of the operation producing this sequence's output, if any.
    pub fn output_label(&self) -> Option<&str> {
        match self.output? {
            OutputPinRef::Operation { op, .. } => self.operations.get(op.0)?.label(),
            OutputPinRef::Source(_) => None,
        }
    }
}
