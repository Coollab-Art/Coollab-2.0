//! How an op that makes calls plans them: from the data of a few of its
//! inputs, before anything reading it is keyed. The pull decides each
//! planned call as a pull of its own, and keys the op by what its plan
//! chose and by its callees' outputs (`call_pull/`, `243-Planned Calls.md`).

use crate::graph::PullKind;
use crate::graph::loaded_executable::CallingOp;
use crate::graph::loaded_executable::{LoadedExecutable, StateAccess};
use crate::jobs::ModeKind;
use crate::operations::{ClipClock, DataFunctionId, OpCall, SwitcherState, TickSchedule};
use crate::prelude::*;
use std::collections::BTreeMap;

/// How an op kind plans the calls it makes.
pub(crate) struct Planner<Op> {
    /// The function each of its calls runs, given the function holding it:
    /// the one place that says it. Its plan only chooses which calls run.
    pub callees: fn(&Op, &DataFunctionCode) -> Result<Callees>,
    /// The pins it passes to the calls it makes (`PlannedArgument::Pin`): a
    /// call's arguments. Its other pins are its plan inputs, whose data its
    /// plan reads (a switcher's selector, a match's option): the pull
    /// computes them before planning, and keys the op by what the plan chose
    /// of them instead. A role pin it forwards can be a plan input too (the
    /// switcher's current time, which its transition is timed by).
    pub argument_pins: fn(&Op) -> Vec<Operand>,
    /// The role pins it forwards to its bodies, which every call it plans
    /// gets after the arguments its plan gives: `None` for an op whose
    /// callee's roles are ordinary arguments (a scene's call).
    pub forwarded_roles: fn(&Op) -> Option<&ForwardedRoles>,
    /// Its plan reads the simulation's state: the entry a state read
    /// samples, the scenes a switcher shows.
    pub reads_state: bool,
    /// What its plan changes of the simulation's state in a step.
    pub state_change: fn(&Op) -> PlanStateChange,
    pub plan: fn(&Op, &mut PlanContext<'_>) -> Result<CallPlan>,
}

/// What an op's plan changes of the simulation's state in a step: an op
/// whose plan changes any is of its function's step half, which a tick or a
/// substep runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlanStateChange {
    Nothing,
    /// A switcher's state - what it shows, the crossfade under way - and its clips' clocks.
    SwitcherState,
    /// The steps of its callee, at a rate of its own: run while the op is
    /// decided, they read every argument it passes.
    CalleeSteps,
}

/// What an op's plan decided.
#[derive(Debug)]
pub(crate) struct CallPlan {
    /// The key of what the plan chose that its callees' output keys do not
    /// say: the scenes a switcher shows, the case a match takes. Never the
    /// plan inputs themselves, which key the op in no other way: two
    /// selectors wrapping to one scene key one switcher.
    pub choice: Key,
    pub planned: Planned,
    /// The steps of its callee to run before its calls are decided, one after
    /// the other, each a pull of the callee's step half made as it is
    /// decided: a call at a rate of its own, its ticks at a fixed rate or its
    /// substeps at a minimum rate.
    pub callee_steps: Vec<PlannedCall>,
}

#[derive(Debug)]
pub(crate) enum Planned {
    Calls {
        /// The calls it makes, in the order its `execute` may make them.
        calls: Vec<PlannedCall>,
        /// The one whose outputs are the op's, when one is: `None` when its
        /// `execute` makes its output out of theirs.
        output: Option<usize>,
    },
    /// Its outputs, which planning already gave: it makes no call and does
    /// not run (a state read sampling an entry).
    Outputs(Vec<Data>),
}

impl CallPlan {
    pub(crate) fn calls(choice: Key, calls: Vec<PlannedCall>, output: Option<usize>) -> Self {
        Self {
            choice,
            planned: Planned::Calls { calls, output },
            callee_steps: Vec::new(),
        }
    }

    pub(crate) fn outputs(choice: Key, outputs: Vec<Data>) -> Self {
        Self {
            choice,
            planned: Planned::Outputs(outputs),
            callee_steps: Vec::new(),
        }
    }
}

/// A call an op makes: which of its callees, whose function `Operation::callees`
/// says, and with what.
#[derive(Debug, Clone)]
pub(crate) struct PlannedCall {
    pub callee: CallIndex,
    pub arguments: Vec<PlannedArgument>,
    pub half: CallHalf,
}

impl PlannedCall {
    /// A call pulled whole, as its caller is.
    pub(crate) fn whole(callee: CallIndex, arguments: Vec<PlannedArgument>) -> Self {
        Self {
            callee,
            arguments,
            half: CallHalf::Whole,
        }
    }
}

/// What of its callee a call pulls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallHalf {
    /// All of it, as its caller is pulled: in a step - or a step half - its
    /// sinks and its output, its state stepped once; in a render, or the
    /// output half of a call at a rate of its own, its output alone.
    Whole,
    /// Its step half alone (`FunctionAnalysis::reachable_in_step_half`): one
    /// step of the callee of a call at a rate of its own, a tick at a fixed
    /// rate or a substep at a minimum rate (`251-Fixed-Rate Calls.md`,
    /// `272-Substepped Calls.md`).
    StepHalf,
    /// Its output alone, its state not stepped: the output of a call at a
    /// rate of its own, its callee's steps run.
    Output,
}

/// An argument a planned call is made with.
#[derive(Debug, Clone)]
pub(crate) enum PlannedArgument {
    /// What feeds the op's argument pin at this index
    /// (`Planner::argument_pins`).
    Pin(usize),
    /// Data the plan made: the option's inner value, a transition's
    /// progress.
    Data(KeyedData),
    /// An output of one of the op's earlier calls, the call by its position
    /// among them, the output by its index: a transition's scenes.
    OutputOf { call: usize, output: usize },
}

/// What an op's plan reads: its plan inputs, and the state of the call it
/// runs in, which a step's plan may change.
pub(crate) struct PlanContext<'a> {
    pub(crate) inputs: PinResolver<'a>,
    pub(crate) state: StateAccess<'a>,
    /// The function the op runs in: what declares its states.
    pub(crate) function: &'a DataFunction,
    /// The identity of each of its states' seeds (`seed_stamp`).
    pub(crate) seed_identities: &'a SeedIdentities,
    pub(crate) path: &'a CallPath,
    pub(crate) op: OpIndex,
    /// The half of its function the op is in.
    pub(crate) half: FunctionHalf,
    /// The op is a state read lending its entry to its state's write
    /// (`FunctionAnalysis::lends_its_entry`).
    pub(crate) lends_its_entry: bool,
    /// What the op's calls run.
    pub(crate) executable: &'a LoadedExecutable,
    pub(crate) mode: ModeKind,
    /// What degrades the op's outputs, found while planning.
    pub(crate) warnings: Vec<Error>,
    /// The runs of the states the plan read (`note_state_run`).
    pub(crate) lineage: Lineage,
}

impl<'a> PlanContext<'a> {
    /// What the author called the op, if anything (`DataFunction::label`).
    pub(crate) fn op_label(&self) -> Option<&'a str> {
        self.function.label(self.op)
    }

    #[track_caller]
    pub(crate) fn resolve<T: PinPayload>(&self, pin: &InputPin<T>) -> Result<T::Output> {
        self.inputs.resolve(pin)
    }

    pub(crate) fn resolve_data(&self, from: Operand) -> Result<Data> {
        self.inputs.resolve_data(from)
    }

    pub(crate) fn input_key(&self, from: Operand) -> Result<Key> {
        self.inputs.input_key(from)
    }

    pub(crate) fn warn(&mut self, warning: Error) {
        self.warnings.push(warning);
    }

    /// Notes that the plan read the state run `run`, which the op's outputs
    /// derive from.
    pub(crate) fn note_state_run(&mut self, run: Key) {
        self.lineage = self.lineage.join(Lineage::of_run(run));
    }

    /// The output half of a call at a rate of its own, pulled in a step,
    /// renders (`CallHalf::Output`).
    pub(crate) fn pull_kind(&self) -> PullKind {
        self.state.pull_kind()
    }

    /// Whether the pull waits for every job (`Await`), or shows what stands
    /// in for one (`Live`).
    pub(crate) fn mode(&self) -> ModeKind {
        self.mode
    }

    /// How many steps the call the op runs in ran, this one included.
    pub(crate) fn steps_of_call(&self) -> u64 {
        self.state.read().steps_of(self.path)
    }

    /// The parameters of the function the op's `callee` runs.
    pub(crate) fn callee_parameters(
        &self,
        callee: CallIndex,
    ) -> Result<&BTreeMap<usize, Parameter>> {
        let (function, _) = self.callee_path(callee)?;
        self.executable.parameters_of(function)
    }

    /// The identity of the seed of the state `id` (`seed_stamp`).
    pub(crate) fn seed_identity(&self, id: StateId) -> Result<Key> {
        self.seed_identities.of(id)
    }

    pub(crate) fn state_declaration(&self, id: StateId) -> Result<&StateDeclaration> {
        self.function.code.state(id)
    }

    /// The history of the state `id` of the call the op runs in.
    pub(crate) fn state_history(&self, id: StateId) -> Option<&StateHistory> {
        self.state.read().states.history(self.path, id)
    }

    /// The history of the state `id`, to change: a step's only.
    pub(crate) fn state_history_mut(&mut self, id: StateId) -> Result<Option<&mut StateHistory>> {
        Ok(self.state.changeable()?.states.history_mut(self.path, id))
    }

    /// What the switcher shows, kept under the call it runs in and its site.
    pub(crate) fn switcher_state(&self) -> Option<&SwitcherState> {
        let key = (self.path.clone(), CallingOp::of(self.function, self.op));
        self.state.read().switchers.get(&key)
    }

    /// The switcher's state, to change: a step's work, an error in a render.
    pub(crate) fn change_switcher_state(&mut self) -> Result<&mut SwitcherState> {
        let key = (self.path.clone(), CallingOp::of(self.function, self.op));
        Ok(self.state.changeable()?.switchers.entry(key).or_default())
    }

    /// The clock of the switcher's clip `callee`, kept with its call.
    pub(crate) fn clip_clock(&self, callee: CallIndex) -> Result<Option<ClipClock>> {
        let (_, path) = self.callee_path(callee)?;
        Ok(self.state.read().clip_clock_of(&path))
    }

    /// Sets the clock of the switcher's clip `callee`: a step's work, an error in a render.
    pub(crate) fn set_clip_clock(&mut self, callee: CallIndex, clock: ClipClock) -> Result<()> {
        let (_, path) = self.callee_path(callee)?;
        self.state.changeable()?.set_clip_clock(path, clock);
        Ok(())
    }

    /// Starts the switcher's clip `callee` over as if freshly placed
    /// (`SimulationState::restart_call`): a step's work, an error in a render.
    pub(crate) fn restart_clip(&mut self, callee: CallIndex) -> Result<()> {
        let (_, path) = self.callee_path(callee)?;
        self.state.changeable()?.restart_call(&path);
        Ok(())
    }

    /// The step a call pulled now steps in (`SimulationState::step_generation`).
    pub(crate) fn step_generation(&self) -> u64 {
        self.state.read().step_generation
    }

    /// When the fixed-rate call ticks next, `None` before its first step:
    /// kept with its callee's steps, under its callee's path, which a
    /// recompile keeping it at a fixed rate finds again.
    pub(crate) fn tick_schedule(&self) -> Result<Option<TickSchedule>> {
        let (_, path) = self.callee_path(OpCall::FUNCTION_CALLEE)?;
        Ok(self.state.read().tick_schedule_of(&path))
    }

    /// Sets when the fixed-rate call ticks next: a step's work, an error in a
    /// render.
    pub(crate) fn set_tick_schedule(&mut self, schedule: TickSchedule) -> Result<()> {
        let (_, path) = self.callee_path(OpCall::FUNCTION_CALLEE)?;
        self.state.changeable()?.set_tick_schedule(path, schedule);
        Ok(())
    }

    /// Whether this step is the first to run the substeps of the call at a
    /// minimum rate, which it then has: a step resumed after a pending job is
    /// the same step, and must not run them twice. A step's work, an error
    /// in a render.
    pub(crate) fn first_to_substep(&mut self) -> Result<bool> {
        let (_, path) = self.callee_path(OpCall::FUNCTION_CALLEE)?;
        Ok(self.state.changeable()?.first_to_substep(path))
    }

    /// How many steps the callee of the call ran, its substeps' and ticks'
    /// included.
    pub(crate) fn callee_step_count(&self) -> Result<u64> {
        let (_, path) = self.callee_path(OpCall::FUNCTION_CALLEE)?;
        Ok(self.state.read().steps_of(&path))
    }

    fn callee_path(&self, callee: CallIndex) -> Result<(DataFunctionId, CallPath)> {
        self.path.call_at(self.function, self.op, callee)
    }
}
