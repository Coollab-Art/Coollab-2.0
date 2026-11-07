//! `RtFunctionDesc`: the compiler's wgpu-free, flat, topologically-ordered
//! output that the runtime instantiates into a live `RtFunction`. Operations are
//! the executed/cached sequence; sources are an unordered pool resolved on
//! reference. Nesting is flattened away before this form, except for a *gated*
//! container's body, which is its own compilation unit and so its own nested
//! desc. See `85-IrGraph and OpList.md`.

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
    /// The longest audio buffer this desc or a function nested in it reads:
    /// what a simulation of it leases from the audio input.
    pub fn max_audio_input_duration(&self) -> Option<std::time::Duration> {
        self.operations
            .iter()
            .flat_map(|operation| {
                operation.audio_input_duration().into_iter().chain(
                    operation
                        .nested_functions()
                        .into_iter()
                        .filter_map(RtFunctionDesc::max_audio_input_duration),
                )
            })
            .max()
    }

    /// Every variable this desc and its nested units declare - what the app seeds
    /// the blackboard from.
    pub fn all_variables(&self) -> Vec<&(VariableId, NamedVariable)> {
        let mut all: Vec<&(VariableId, NamedVariable)> = self.variables.iter().collect();
        for operation in &self.operations {
            for nested in operation.nested_functions() {
                all.extend(nested.all_variables());
            }
        }
        all
    }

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
