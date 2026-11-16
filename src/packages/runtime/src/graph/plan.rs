//! How an op that makes calls plans them: from the data of a few of its
//! inputs, before anything reading it is keyed. The pull decides each
//! planned call as a pull of its own, and keys the op by what its plan
//! decided and by its callees' outputs (`call_pull.rs`).

use crate::graph::PullKind;
use crate::graph::loaded_module::StateAccess;
use crate::operations::SwitcherState;
use crate::prelude::*;

/// How an op kind plans the calls it makes.
pub(crate) struct Planner<Op> {
    /// The input pins whose data its plan reads (a switcher's selector and
    /// clock, a match's option): the pull computes them before planning.
    pub inputs: fn(&Op) -> Vec<OutputPinRef>,
    pub plan: fn(&Op, &mut PlanContext<'_>) -> Result<CallPlan>,
}

/// What an op's plan decided.
#[derive(Debug)]
pub(crate) struct CallPlan {
    /// What keys the decision, which its callees' output keys do not say: the
    /// scenes a switcher shows, the case a match takes. Never the plan inputs
    /// themselves, which key the op in no other way: two selectors wrapping
    /// to one scene key one switcher.
    pub decision: Key,
    pub planned: Planned,
}

#[derive(Debug)]
pub(crate) enum Planned {
    /// The calls it makes, in the order its `execute` may make them.
    Calls(Vec<PlannedCall>),
    /// Its outputs, which planning already gave: it makes no call and does
    /// not run (a state read sampling an entry).
    Resolved(Vec<Data>),
}

impl CallPlan {
    pub(crate) fn calls(decision: Key, calls: Vec<PlannedCall>) -> Self {
        Self {
            decision,
            planned: Planned::Calls(calls),
        }
    }
}

/// A call an op makes: which slot, whose function `Operation::call_slots`
/// says, and with what.
#[derive(Debug, Clone)]
pub(crate) struct PlannedCall {
    pub slot: usize,
    pub arguments: Vec<PlannedArgument>,
}

/// An argument a planned call is made with.
#[derive(Debug, Clone)]
pub(crate) enum PlannedArgument {
    /// What feeds one of the op's input pins.
    Pin(OutputPinRef),
    /// A value the plan made: a channel's buffer, the option's inner value,
    /// a transition's progress.
    Value(KeyedData),
    /// The output of one of the op's earlier calls, by its position among
    /// them: a transition's scenes.
    OutputOf(usize),
}

/// What an op's plan reads: its plan inputs, and the state of the call it
/// runs in, which a step's plan may change.
pub(crate) struct PlanContext<'a> {
    pub(crate) inputs: PinResolver<'a>,
    pub(crate) state: StateAccess<'a>,
    /// The function the op runs in: what declares its states.
    pub(crate) function: &'a Function,
    pub(crate) path: &'a CallPath,
    pub(crate) op: OpIndex,
    /// What degrades the op's outputs, found while planning.
    pub(crate) warnings: Vec<Error>,
}

impl PlanContext<'_> {
    #[track_caller]
    pub(crate) fn resolve<T: PinType>(&self, pin: &InputPin<T>) -> Result<T::Output> {
        self.inputs.resolve(pin)
    }

    pub(crate) fn resolve_data(&self, from: OutputPinRef) -> Result<Data> {
        self.inputs.resolve_data(from)
    }

    pub(crate) fn input_key(&self, from: OutputPinRef) -> Result<Key> {
        self.inputs.input_key(from)
    }

    pub(crate) fn warn(&mut self, warning: Error) {
        self.warnings.push(warning);
    }

    pub(crate) fn pull_kind(&self) -> PullKind {
        self.state.pull_kind()
    }

    /// How many steps the simulation ran, this one included.
    pub(crate) fn step_count(&self) -> u64 {
        self.state.read().step_count
    }

    pub(crate) fn state_declaration(&self, id: StateId) -> Result<&StateDeclaration> {
        self.function.state(id)
    }

    /// The history of the state `id` of the call the op runs in.
    pub(crate) fn state_history(&self, id: StateId) -> Option<&StateHistory> {
        self.state.read().states.history(self.path, id)
    }

    // HACK(Switcher) Until its PinSemantic redesign, a switcher keeps a state
    // of its own, under its call path and position.
    pub(crate) fn switcher_state(&self) -> Option<&SwitcherState> {
        self.state
            .read()
            .switchers
            .get(&(self.path.clone(), self.op))
    }

    /// The switcher's state, to change: a step's work, an error in a render.
    pub(crate) fn change_switcher_state(&mut self) -> Result<&mut SwitcherState> {
        let key = (self.path.clone(), self.op);
        Ok(self.state.changeable()?.switchers.entry(key).or_default())
    }
}
