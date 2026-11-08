use crate::graph::{StateEntry, StateHistory};
use crate::prelude::*;

/// Outputs the value the state `id` had `frames_ago` steps back. On a miss -
/// nothing written that far back yet, or further back than its history
/// reaches - it calls the state's initial function, like a `Switcher` scene.
///
/// The state lives in the simulation, under the call the op runs in, reached
/// through the context; the function declares it (`Function::states`).
#[derive(Debug, Clone, Hash)]
pub struct OpStateRead {
    pub id: StateId,
    pub frames_ago: InputPin<DtyInt>,
}

impl OpStateRead {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.frames_ago.from]
    }

    /// The entry of `history` read in step `step`, `frames_ago` back: what
    /// `execute` outputs, and what the key pass keys the read by. `None` is a
    /// miss, served by the initial function.
    pub(crate) fn sampled<'a>(
        &self,
        history: Option<&'a StateHistory>,
        step: u64,
        frames_ago: i64,
    ) -> Option<&'a StateEntry> {
        let frames_ago = u64::try_from(frames_ago).ok().filter(|&ago| ago >= 1)?;
        history?.sample(step.checked_sub(frames_ago)?)
    }
}

impl Execute for OpStateRead {
    fn label(&self) -> &str {
        "StateRead"
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let frames_ago = ctx.resolve(&self.frames_ago)?.0;

        // `frames_ago < 1` is a runtime user error (the pin can be driven by any
        // variable), not a compiler bug - treat it as a miss and serve the
        // initial value rather than failing the whole render, and say so.
        if frames_ago < 1 {
            ctx.warn(
                user_error!("a state is read {frames_ago} frames ago: it shows its initial value")
                    .fix("read it 1 frame ago or more"),
            );
        } else if let Some(entry) =
            self.sampled(ctx.state_history(self.id), ctx.step_count(), frames_ago)
        {
            return Ok(vec![entry.value.data.clone()]);
        }

        let initial = ctx.state_declaration(self.id)?.initial;
        Ok(vec![ctx.call(0, initial, &[])?.data])
    }
}
