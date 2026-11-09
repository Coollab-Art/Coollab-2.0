use crate::jobs::JobHandle;
use crate::operations::{AuthoredId, OpCall, SwitcherState};
use crate::prelude::*;
use std::any::Any;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use utils::lock;

/// Where a call is, from the entry function: a hash chain of the call sites
/// that led to it. What a call's state is kept under, so the same function
/// called from two places keeps two states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CallPath(Key);

impl CallPath {
    pub(crate) fn entry() -> Self {
        Self(Key::of(&"entry"))
    }

    /// The path of the `slot`-th call made at `site` (a switcher's scene, a
    /// per-channel body's channel).
    pub(crate) fn child(self, site: CallSite, slot: usize) -> Self {
        Self(Key::of(&(self.0, site, slot)))
    }
}

/// Where in its function an op making calls is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CallSite {
    /// The node the op places: the same across a recompile wherever the op
    /// lands.
    Authored(AuthoredId),
    /// The op's index, for an op no node placed (one a format generates: a
    /// state's initial, a channel's body, the switcher until its redesign),
    /// which an edit of the function may move.
    Op(OpIndex),
}

impl CallSite {
    /// Where `op`, one of `function`'s ops, makes its calls.
    pub(crate) fn of(function: &Function, op: OpIndex) -> Self {
        match function.operations.get(op.0) {
            Some(Operation::Call(OpCall {
                site: Some(site), ..
            })) => Self::Authored(*site),
            _ => Self::Op(op),
        }
    }

    /// The op of `function` at this site, if it still has one.
    pub(crate) fn op_in(self, function: &Function) -> Option<OpIndex> {
        match self {
            CallSite::Authored(site) => function
                .operations
                .iter()
                .position(|operation| {
                    matches!(operation, Operation::Call(OpCall { site: Some(placed), .. }) if *placed == site)
                })
                .map(OpIndex),
            // An op a node placed is found by its node: at its index, the
            // site of the call is the node's, not this one.
            CallSite::Op(op) => (op.0 < function.operations.len()
                && Self::of(function, op) == self)
                .then_some(op),
        }
    }
}

/// How a call was made: what a recompile finds its path again by
/// (`SimulationState::carry_over`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct CallOrigin {
    /// The path of the call the op making it runs in.
    pub parent: CallPath,
    pub site: CallSite,
    pub slot: usize,
}

/// What a simulation keeps between pulls. A step changes it - each call's
/// roots' last outputs and keys, the states' histories, the switchers'
/// selection - and a render only reads it; what a render may still change,
/// behind a lock, changes nothing it shows: what its ops keep between
/// frames (a video decoder's cursor), what it read, what ran.
#[derive(Debug)]
pub(crate) struct SimulationState {
    /// This simulation among all the runtime's: what a file read with no
    /// content hash keys itself on (`KeyKind::UnhashedFile`).
    pub instance: u64,
    /// How many steps ran: what an op reading state keys itself on, so a
    /// render between two steps finds the step's outputs, and what a state's
    /// past is counted in.
    pub step_count: u64,
    pub(super) calls: HashMap<CallPath, CallMemory>,
    /// How each call a step made was made: what a recompile finds a state's
    /// call again by (`carry_over`).
    pub(super) call_origins: HashMap<CallPath, CallOrigin>,
    pub states: StateStore,
    // HACK(Switcher) The switcher keeps a state of its own until PinSemantic
    // redesigns it (`222-Flat Module.md`).
    pub switchers: HashMap<(CallPath, OpIndex), SwitcherState>,
    /// What an op keeps between frames that is no output - a video
    /// decoder's cursor - per call and op.
    pub op_states: Mutex<HashMap<(CallPath, OpIndex), Box<dyn Any + Send>>>,
    /// The store entries read or published since the last step began,
    /// renders included: held, so a trim leaves them be (`223-Step and
    /// Render.md`).
    pub(super) working_set: Mutex<HashMap<Key, Arc<KeyedOutputs>>>,
    /// The jobs the last step asked for, and every render since: held, so a
    /// job runs on while the simulation waits on it, and its result stays
    /// for the pull that takes it (`228-Async Ops as Jobs.md`).
    pub(crate) jobs: Mutex<HashMap<Key, JobHandle>>,
    /// The ops that ran since the last step began, calls included.
    // TODO(Runtime) A debug window listing them is the viewer `Debug Option.md`
    // wants for the executor, built the first time someone needs to see it.
    pub(super) executed: Mutex<Vec<(CallPath, OpIndex)>>,
}

impl SimulationState {
    pub fn new() -> Self {
        static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(0);
        Self {
            instance: NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed),
            step_count: 0,
            calls: HashMap::new(),
            call_origins: HashMap::new(),
            states: StateStore::default(),
            switchers: HashMap::new(),
            op_states: Mutex::default(),
            working_set: Mutex::default(),
            jobs: Mutex::default(),
            executed: Mutex::default(),
        }
    }

    /// The ops of the entry function that ran since the last step began.
    #[cfg(test)]
    pub fn executed_ops(&self) -> Vec<OpIndex> {
        lock(&self.executed)
            .iter()
            .filter(|(path, _)| *path == CallPath::entry())
            .map(|(_, op)| *op)
            .collect()
    }

    /// Begins a step: what ran and what was used are the step's from now.
    pub(super) fn begin_step(&mut self) {
        self.step_count += 1;
        self.executed
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.working_set
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    pub(super) fn keep_in_working_set(&self, entry: Arc<KeyedOutputs>) {
        lock(&self.working_set).insert(entry.key, entry);
    }
}

/// The simulation's state as a pull reaches it: a step changes it, a render
/// only reads it - which is what makes a render pure, and an export between
/// two frames leave the next one as it would have been.
pub(crate) enum StateAccess<'a> {
    Step(&'a mut SimulationState),
    Render(&'a SimulationState),
}

impl StateAccess<'_> {
    pub fn read(&self) -> &SimulationState {
        match self {
            StateAccess::Step(state) => state,
            StateAccess::Render(state) => state,
        }
    }

    /// The state, to change: a step's only, an error in a render.
    pub fn changeable(&mut self) -> Result<&mut SimulationState> {
        match self {
            StateAccess::Step(state) => Ok(state),
            StateAccess::Render(_) => Err(internal_error!(
                "a render tried to change the simulation, which only a step does"
            )),
        }
    }

    pub fn is_step(&self) -> bool {
        matches!(self, StateAccess::Step(_))
    }

    /// Records how the call at `path` was made, in a step: only a step
    /// writes the states a recompile carries over.
    pub fn record_call(&mut self, path: CallPath, origin: CallOrigin) {
        if let StateAccess::Step(state) = self {
            state.call_origins.entry(path).or_insert(origin);
        }
    }

    pub fn reborrow(&mut self) -> StateAccess<'_> {
        match self {
            StateAccess::Step(state) => StateAccess::Step(state),
            StateAccess::Render(state) => StateAccess::Render(state),
        }
    }
}

/// What a call keeps between pulls, written by a step: a render starts from
/// a copy and drops it.
#[derive(Debug, Clone)]
pub(super) struct CallMemory {
    /// The last outputs of the output op and of the sinks. The output op's
    /// is what the call returns; a sink's proves its effect - writing this
    /// simulation's state - happened under its key, which a store entry,
    /// written by any simulation, cannot.
    pub(super) root_outputs: Vec<Option<Arc<KeyedOutputs>>>,
    /// The key each op last had an output of its own under: what a `Live`
    /// pull finds in the store to show for the op while it is pending
    /// (`228-Async Ops as Jobs.md`). A key, not the outputs: the store
    /// decides what is kept, within its budget.
    pub(super) last_keys: Vec<Option<Key>>,
}

impl CallMemory {
    pub(super) fn new(op_count: usize) -> Self {
        Self {
            root_outputs: vec![None; op_count],
            last_keys: vec![None; op_count],
        }
    }
}
