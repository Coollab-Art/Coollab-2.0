use crate::prelude::*;

/// Outputs the value the state `id` had `steps_ago` steps back, or on a miss
/// its initial value (the `initial` function, called with no argument).
///
/// The state lives in the simulation, under the call the op runs in, reached
/// through the context; the function declares it (`Function::states`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpStateRead {
    pub label: Option<String>,
    pub id: StateId,
    pub steps_ago: InputPin<DtyInt>,
}

impl OpStateRead {
    /// The call slot of the state's initial-value function, its only one.
    pub(crate) const INITIAL_SLOT: usize = 0;
}

impl Execute for OpStateRead {
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let steps_ago = ctx.resolve(&self.steps_ago)?.0;
        let depth = ctx.state_declaration(self.id)?.history_depth;
        let sampled = sample_state(
            ctx.state_history(self.id),
            ctx.step_count(),
            steps_ago,
            depth,
        )
        .map(|entry| entry.value.data.clone());
        // A read outside `1..=history_depth` is a runtime user error (the pin
        // can be driven by any variable), not a compiler bug - treat it as a
        // miss and serve the initial value rather than failing the whole
        // render, and say so.
        match sampled {
            Ok(data) => return Ok(OpOutput::Ready(vec![data])),
            Err(StateMiss::NotInThePast) => ctx.warn(
                user_error!("a state is read {steps_ago} steps ago: it shows its initial value")
                    .fix("read it 1 step ago or more"),
            ),
            Err(StateMiss::TooFarBack { depth }) => ctx.warn(
                user_error!(
                    "a state is read {steps_ago} steps ago, further back than the {depth} it keeps: it shows its initial value"
                )
                .fix(format!("read it {depth} steps ago or less")),
            ),
            Err(StateMiss::NotWrittenYet) => {}
        }
        let CallOutcome::Output(initial) = ctx.call(Self::INITIAL_SLOT, &[])? else {
            return Ok(OpOutput::Pending);
        };
        Ok(OpOutput::Ready(vec![initial.data]))
    }
}

impl OpTraits for OpStateRead {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::StateRead,
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
