use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// Writes `next` as the value of the state `id` in this step. A sink:
/// nothing reads it, it outputs nothing, and a render never runs it.
///
/// The state lives in the simulation, under the call the op runs in, reached
/// through the context; the function declares it (`Function::states`).
#[derive(Debug, Clone, Hash)]
pub struct OpStateWrite {
    pub id: StateId,
    /// Of the state's declared data type, which only the declaration says.
    pub next: UntypedInputPin,
}

impl OpStateWrite {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        // The step is read from the simulation (not a version-contributing
        // input), so only the value counts: an unchanged value means an
        // unchanged write, so the op cache-skips and leaves no redundant entry.
        vec![self.next.from]
    }
}

impl Execute for OpStateWrite {
    fn label(&self) -> &str {
        "StateWrite" // TODO(Feedback) maybe nice to show the state id in the label?
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<Execution> {
        // The `Data` itself, not a view of it: holding it is what keeps a
        // pooled allocation alive across steps, and what keeps any op from
        // writing into it: a write goes in place only into an allocation its
        // writer holds alone (`225-Ownership and In-Place Writes.md`).
        let next = KeyedData {
            key: ctx.input_key(self.next.from)?,
            data: ctx.resolve_data(self.next.from)?,
        };
        ctx.write_state(self.id, next)?;
        // No output: the call's root output (`CallMemory::root_outputs`) still
        // records, under this op's key, that the write ran, and nothing reads
        // a sink's data - returning it would only hold the allocation once more.
        Ok(Execution::Ready(vec![]))
    }
}
