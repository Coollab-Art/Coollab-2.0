use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// Outputs the value the state `id` had `steps_ago` steps back, or on a miss
/// its seed (the `seed` function, called with `seed_arguments` and the roles
/// it reads).
///
/// The state lives in the simulation, under the call the op runs in, reached
/// through the context; the function declares it (`Function::states`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpStateRead {
    pub label: Option<String>,
    pub id: StateId,
    /// 1 or more in the step half, where 0 is what the step is about to
    /// write; 0 or more in the output half, decided once the step wrote
    /// (`FunctionAnalysis::steps_as_halves`).
    pub steps_ago: InputPin<DtyInteger>,
    /// What the seed is called with, fed as the state's write's are: the
    /// entries written while they keyed otherwise are not seen, so their key
    /// changing re-seeds the state.
    pub seed_arguments: Vec<UntypedInputPin>,
    /// The role pins the seed reads, which it passes on.
    #[input_pins]
    pub roles: ForwardedRoles,
}

impl OpStateRead {
    /// The callee index of the state's seed, its only one.
    pub(crate) const SEED_CALLEE: CallIndex = CallIndex::Fixed(0);

    /// The entry it samples, or on a miss its call to the seed, keyed by why
    /// it missed: a miss outside the steps its half may read warns.
    fn plan(&self, ctx: &mut PlanContext<'_>) -> Result<CallPlan> {
        let steps_ago = ctx.resolve(&self.steps_ago)?.0;
        let sample = StateSample {
            step: ctx.steps_of_call(),
            steps_ago,
            depth: ctx.state_declaration(self.id)?.history_depth,
            seeded_with: seed_arguments_key_of(&self.seed_arguments, |from| ctx.input_key(from))?,
            half: ctx.half,
        };
        // Taken out of the history when the state's write is the only one to
        // read it, so the update feeding the write holds it alone.
        let sampled = match ctx.lends_its_entry && sample.half == FunctionHalf::Step {
            true => lend_state(ctx.state_history_mut(self.id)?, sample).map(|entry| entry.value),
            false => {
                sample_state(ctx.state_history(self.id), sample).map(|entry| entry.value.clone())
            }
        };
        let miss = match sampled {
            Ok(value) => return Ok(CallPlan::outputs(value.key, vec![value.data])),
            Err(miss) => miss,
        };
        // A read outside the steps it may read is a runtime user error (the
        // pin can be driven by any variable), not a compiler bug - treat it
        // as a miss and serve the seed rather than failing the whole render,
        // and say so.
        match miss {
            StateMiss::NotInThePast => ctx.warn(
                user_error!("a state is read {steps_ago} steps ago: it shows its seed").fix(
                    match sample.half {
                        FunctionHalf::Step => "read it 1 step ago or more: it feeds what this step changes (a state's write, a switcher, a scene with a state of its own), which reads it before the step writes",
                        FunctionHalf::Output => "read it 0 steps ago or more",
                    },
                ),
            ),
            StateMiss::TooFarBack { depth } => ctx.warn(
                user_error!(
                    "a state is read {steps_ago} steps ago, further back than the {depth} it keeps: it shows its seed"
                )
                .fix(format!("read it {depth} steps ago or less")),
            ),
            StateMiss::NotWrittenYet => {}
        }
        let arguments = (0..self.seed_arguments.len())
            .map(PlannedArgument::Pin)
            .collect();
        Ok(CallPlan::calls(
            // What it warns of, which the seed's output key does not say.
            Key::of(&(miss, steps_ago)),
            vec![PlannedCall::whole(Self::SEED_CALLEE, arguments)],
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
        // only in their seed key differently in the store every simulation
        // shares.
        config_key: |op, function| Ok(Key::of(&(op, function.state(op.id)?))),
        keying: Keying::Plan(Planner {
            // The state's seed is declared by the function holding the read
            // (`229-State Across Recompiles.md`).
            callees: |op, function| Ok(Callees::Fixed(vec![function.state(op.id)?.seed])),
            argument_pins: |op| op.seed_arguments.iter().map(|pin| pin.from).collect(),
            forwarded_roles: |op| Some(&op.roles),
            reads_state: true,
            plan_changes_state: |_| false,
            plan: |op, ctx| op.plan(ctx),
        }),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
