use crate::prelude::*;

/// Outputs the value the state `id` had `steps_ago` steps back, or on a miss
/// its initial value (the `initial` function, called with no argument).
///
/// The state lives in the simulation, under the call the op runs in, reached
/// through the context; the function declares it (`Function::states`).
#[derive(Debug, Clone, Hash)]
pub struct OpStateRead {
    pub id: StateId,
    pub steps_ago: InputPin<DtyInt>,
}

impl OpStateRead {
    /// The call slot of the state's initial-value function, its only one.
    pub(crate) const INITIAL_SLOT: usize = 0;

    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.steps_ago.from]
    }
}

impl Execute for OpStateRead {
    fn label(&self) -> &str {
        "StateRead"
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let steps_ago = ctx.resolve(&self.steps_ago)?.0;
        let declaration = ctx.state_declaration(self.id)?;

        // A read outside `1..=history_depth` is a runtime user error (the pin
        // can be driven by any variable), not a compiler bug - treat it as a
        // miss and serve the initial value rather than failing the whole
        // render, and say so.
        let history_depth = declaration.history_depth.get();
        if steps_ago < 1 {
            ctx.warn(
                user_error!("a state is read {steps_ago} steps ago: it shows its initial value")
                    .fix("read it 1 step ago or more"),
            );
        } else if u64::try_from(steps_ago).is_ok_and(|ago| ago > history_depth as u64) {
            ctx.warn(
                user_error!(
                    "a state is read {steps_ago} steps ago, further back than the {history_depth} it keeps: it shows its initial value"
                )
                .fix(format!("read it {history_depth} steps ago or less")),
            );
        } else if let Some(entry) = ctx
            .state_history(self.id)
            .and_then(|history| history.sample_steps_ago(ctx.step_count(), steps_ago))
        {
            return Ok(OpOutput::Ready(vec![entry.value.data.clone()]));
        }

        let CallOutcome::Output(initial) = ctx.call(Self::INITIAL_SLOT, &[])? else {
            return Ok(OpOutput::Pending);
        };
        Ok(OpOutput::Ready(vec![initial.data]))
    }
}
