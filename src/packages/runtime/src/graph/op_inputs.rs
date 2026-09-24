use crate::prelude::*;
use values::prelude::Value;
use variables::prelude::VariableStore;

/// This operation's gathered inputs: the cached outputs of each producing
/// operation it depends on, keyed by `OpIndex`, plus the enclosing sequence's
/// source pool and external (`GraphInput`) inputs. An operation resolves its own
/// typed pins against this via `GpuContext::resolve_*`.
#[derive(Clone, Copy)]
pub struct OpInputs<'a> {
    pub operation_outputs: &'a HashMap<OpIndex, Arc<VersionedOutputs>>,
    pub sources: &'a [Source],
    pub graph_inputs: &'a [&'a VersionedData],
}

impl<'a> OpInputs<'a> {
    /// One specific output of a producing operation.
    pub fn operation_output(&self, op: OpIndex, output: usize) -> Result<&Data> {
        Ok(self.operation_output_with_version(op, output)?.0)
    }

    /// The version is the producing operation's, not the individual output's -
    /// see `operation_version`.
    pub fn operation_output_with_version(
        &self,
        op: OpIndex,
        output: usize,
    ) -> Result<(&Data, u64)> {
        let outputs = self.operation_outputs(op)?;
        let data = outputs.outputs.get(output).ok_or_else(|| {
            format!(
                "operation {op:?} has {} outputs but output {output} was requested (compiler bug)",
                outputs.outputs.len()
            )
        })?;
        Ok((data, outputs.version))
    }

    /// The version a producing operation's outputs were produced at (one version
    /// per op - all its outputs are produced together).
    pub fn operation_version(&self, op: OpIndex) -> Result<u64> {
        Ok(self.operation_outputs(op)?.version)
    }

    fn operation_outputs(&self, op: OpIndex) -> Result<&VersionedOutputs> {
        self.operation_outputs
            .get(&op)
            .map(Arc::as_ref)
            .ok_or_else(|| format!("operation outputs {op:?} were not gathered").into())
    }

    pub fn source(&self, index: SourceIndex) -> Result<Source> {
        self.sources
            .get(index.0)
            .cloned()
            .ok_or_else(|| format!("source {index:?} out of range").into())
    }

    pub fn graph_input(&self, slot: usize) -> Result<&VersionedData> {
        self.graph_inputs
            .get(slot)
            .copied()
            .ok_or_else(|| format!("graph input slot {slot} not supplied").into())
    }

    /// Resolve a value pin to its current `Value` (a producing op's output, a
    /// constant, or a variable's current value). Needs only `variables`, no GPU
    /// state.
    pub fn resolve_value(
        &self,
        from: OutputPinRef,
        variables: &dyn VariableStore,
    ) -> Result<Value> {
        match from {
            OutputPinRef::Operation { op, output } => match self.operation_output(op, output)? {
                Data::Value(value) => Ok(value.clone()),
                other => Err(format!("value pin fed by non-value data {other:?}").into()),
            },
            OutputPinRef::Source(index) => match self.source(index)? {
                Source::Constant(value) => Ok(value),
                Source::Variable(id) => variables
                    .get(&id)
                    .map(|named| named.value.to_value())
                    .ok_or_else(|| format!("value pin's variable '{id}' not found").into()),
                // A value this unit was called with - a transition's progress,
                // say. The caller supplies it per invocation.
                Source::GraphInput { slot } => match &self.graph_input(slot)?.data {
                    Data::Value(value) => Ok(value.clone()),
                    other => Err(format!(
                        "value pin fed by graph input {slot}, which was supplied {other:?}"
                    )
                    .into()),
                },
                source @ (Source::RenderSize | Source::Date) => {
                    Err(format!("value pin fed by source {source:?} (compiler bug)").into())
                }
            },
        }
    }
}
