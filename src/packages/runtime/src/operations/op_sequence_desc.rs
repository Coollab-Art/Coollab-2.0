//! `OpSequenceDesc`: the compiler's wgpu-free, flat, topologically-ordered
//! output that the runtime instantiates into a live `OpSequence`. Operations are
//! the executed/cached sequence; sources are an unordered pool resolved on
//! reference. Subgraphs are inlined away before this form. See
//! `85-IrGraph and OpList.md`.

use crate::operations::prelude::*;
use variables::prelude::{NamedVariable, VariableId};

#[derive(Debug, Clone, Default)]
pub struct OpSequenceDesc {
    /// Topologically ordered - the execution sequence. Indexed by `OpIndex`.
    pub operations: Vec<OperationDesc>,
    /// Unordered pool; resolved on reference, never executed. Indexed by `SourceIndex`.
    pub sources: Vec<Source>,
    /// The pin whose value is this sequence's result.
    pub output: Option<OutputPinRef>,
    pub resources: Vec<ResourceDesc>,
    pub variables: Vec<(VariableId, NamedVariable)>,
}

impl OpSequenceDesc {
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

    pub fn add_resource(&mut self, resource: ResourceDesc) -> ResourceIndex {
        let index = ResourceIndex(self.resources.len());
        self.resources.push(resource);
        index
    }

    pub fn add_variable(&mut self, id: VariableId, desc: NamedVariable) {
        self.variables.push((id, desc));
    }

    /// Label of the operation producing this sequence's output, if any.
    pub fn output_label(&self) -> Option<&str> {
        match self.output? {
            OutputPinRef::Operation { op, .. } => self.operations.get(op.0)?.label(),
            OutputPinRef::Source(_) => None,
        }
    }
}
