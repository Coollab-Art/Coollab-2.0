use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// Writes `next` as the value of the state `id` in this step, keeping as many
/// past values as the state's declaration says a read may reach. A step root:
/// nothing reads it, and a render never runs it.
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

    fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let history_depth = ctx.state_declaration(self.id)?.history_depth;
        // The `Data` itself, not a view of it: holding it is what keeps a
        // pooled allocation alive across steps.
        let next = KeyedData {
            key: ctx.input_key(self.next.from)?,
            data: ctx.resolve_data(self.next.from)?,
        };
        let data = next.data.clone();
        ctx.write_state(self.id, history_depth, next)?;
        // Pass the value through. The state holding it is what keeps any op
        // from writing into it: a write goes in place only into an allocation
        // its writer holds alone (`225-Ownership and In-Place Writes.md`).
        Ok(vec![data])
    }
}
