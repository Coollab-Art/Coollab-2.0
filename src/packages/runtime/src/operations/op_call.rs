use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// Calls `function` with its arguments, each read from a pin: a scene placed
/// in a graph, whose code is a function of the module rather than pasted into
/// its caller. Its output is the callee's, which the callee keeps: a call
/// is never published itself (`ExecutionPlan`).
#[derive(Debug, Clone, Hash)]
pub struct OpCall {
    pub label: Option<String>,
    pub function: FunctionId,
    /// One per parameter of `function`, in its order.
    pub arguments: Vec<UntypedInputPin>,
}

impl OpCall {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        self.arguments
            .iter()
            .map(|argument| argument.from)
            .collect()
    }
}

impl Execute for OpCall {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Call")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let arguments = self
            .arguments
            .iter()
            .map(|argument| {
                Ok(KeyedData {
                    key: ctx.input_key(argument.from)?,
                    data: ctx.resolve_data(argument.from)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // One callee per op: its call is slot 0.
        let CallOutcome::Output(output) = ctx.call(0, self.function, &arguments)? else {
            return Ok(OpOutput::Pending);
        };
        Ok(OpOutput::Ready(vec![output.data]))
    }
}
