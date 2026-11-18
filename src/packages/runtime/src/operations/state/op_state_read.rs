use crate::prelude::*;

/// Outputs the value the state `id` had `steps_ago` steps back, or on a miss
/// its initial value (the `initial` function, called with the roles it
/// reads).
///
/// The state lives in the simulation, under the call the op runs in, reached
/// through the context; the function declares it (`Function::states`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpStateRead {
    pub label: Option<String>,
    pub id: StateId,
    pub steps_ago: InputPin<DtyInteger>,
    /// The role pins the initial value reads, which it passes on.
    #[input_pins]
    pub roles: ForwardedRoles,
}

impl OpStateRead {
    /// The callee index of the state's initial-value function, its only one.
    pub(crate) const INITIAL_CALLEE: usize = 0;

    /// The entry it samples, or on a miss its call to the initial-value
    /// function, keyed by why it missed: a miss outside `1..=history_depth`
    /// warns.
    fn plan(&self, ctx: &mut PlanContext<'_>) -> Result<CallPlan> {
        let steps_ago = ctx.resolve(&self.steps_ago)?.0;
        let depth = ctx.state_declaration(self.id)?.history_depth;
        let miss = match sample_state(
            ctx.state_history(self.id),
            ctx.call_steps(),
            steps_ago,
            depth,
        ) {
            Ok(entry) => {
                return Ok(CallPlan::outputs(
                    entry.value.key,
                    vec![entry.value.data.clone()],
                ));
            }
            Err(miss) => miss,
        };
        // A read outside `1..=history_depth` is a runtime user error (the pin
        // can be driven by any variable), not a compiler bug - treat it as a
        // miss and serve the initial value rather than failing the whole
        // render, and say so.
        match miss {
            StateMiss::NotInThePast => ctx.warn(
                user_error!("a state is read {steps_ago} steps ago: it shows its initial value")
                    .fix("read it 1 step ago or more"),
            ),
            StateMiss::TooFarBack { depth } => ctx.warn(
                user_error!(
                    "a state is read {steps_ago} steps ago, further back than the {depth} it keeps: it shows its initial value"
                )
                .fix(format!("read it {depth} steps ago or less")),
            ),
            StateMiss::NotWrittenYet => {}
        }
        Ok(CallPlan::calls(
            // What it warns of, which the initial's output key does not say.
            Key::of(&(miss, steps_ago)),
            vec![PlannedCall {
                callee: Self::INITIAL_CALLEE,
                half: CallHalf::Whole,
                arguments: Vec::new(),
            }],
            Some(0),
        ))
    }
}

/// Runs on a miss only: a hit's outputs are its plan's.
impl Execute for OpStateRead {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        Ok(ctx.make_output_call()?.into())
    }
}

impl OpTraits for OpStateRead {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        // With its state's declaration, so two functions whose reads differ
        // only in their initial value key differently in the store every
        // simulation shares.
        config_key: |op, function| Ok(Key::of(&(op, function.state(op.id)?))),
        keying: Keying::Plan(Planner {
            // The state's initial is declared by the function holding the read
            // (`229-State Across Recompiles.md`).
            callees: |op, function| Ok(Callees::Fixed(vec![function.state(op.id)?.initial])),
            argument_pins: |_| Vec::new(),
            forwarded_roles: |op| Some(&op.roles),
            reads_state: true,
            changes_state: |_| false,
            plan: |op, ctx| op.plan(ctx),
        }),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
