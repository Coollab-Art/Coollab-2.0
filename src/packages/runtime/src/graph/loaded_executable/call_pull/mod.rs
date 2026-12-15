// TODO(Runtime) every per-op table here is a `Vec` indexed by `op.0`, sized to
// the function's operations: an `OpTable<T>` indexed by `OpIndex` would hold
// that invariant in one place, and this `expect` would go.
#![expect(
    clippy::indexing_slicing,
    reason = "a per-op table is sized to its function's operations, and an `OpIndex` is one of them"
)]

mod execution;
mod last_step;
mod planned_calls;

use planned_calls::put_back_calls;
pub(crate) use planned_calls::{DecidedCall, DecidedCalls, make_call};

use super::loaded_function::{CallsAtLoad, LoadedFunction, OutputReader, PullMasks, WantedOutputs};
use super::state::{CallMemory, CallPath, KeyInLineage, SimulationState, StateAccess};
use super::{CallScope, LoadedExecutable, Pulled, PulledOutput};
use crate::counters::Counter;
use crate::gpu::cache_store::KeyAsked;
use crate::gpu::frame_encoder::RunningOp;
use crate::graph::keying::{KeyContext, op_key, output_key, planned_key};
use crate::graph::pin_resolver::{CallArgument, kept_outputs};
use crate::graph::plan::{CallHalf, CallPlan, PlanContext, Planned, PlannedArgument, PlannedCall};
use crate::graph::state_store::LentReturn;
use crate::jobs::{JobStatus, JobSuccession, ModeKind, Placeholder, StandIn};
use crate::op_profiler::{OpCallId, OpOutcome, OpSample};
use crate::operations::prelude::OperationKind;
use crate::prelude::*;
use crate::{AuthoredId, UiNodePath};
use std::collections::HashSet;
use std::mem;
use std::time::Duration;
use utils::lock;
use web_time::Instant;

/// One pull of one call: its keys and its transients, which live only as
/// long as the pull. It runs in two passes, in index order. Deciding gives
/// every op its key and its status, which may be a stand-in for a job not
/// done, and asks the store once per key. An op making calls is planned from
/// the data of its plan inputs, which deciding computes ahead, and each call
/// it plans is decided as a pull of its own. Running then runs the ops whose
/// outputs are not at hand (`228-Async Ops as Jobs.md`, `243-Planned Calls.md`).
pub(super) struct CallPull<'a> {
    function: &'a LoadedFunction,
    path: CallPath,
    scope: PullScope,
    /// The function's outputs its caller reads: the pull computes them
    /// alone.
    wanted_outputs: WantedOutputs,
    /// Which ops it decides, and which roots it wants
    /// (`FunctionAnalysis::masks`).
    masks: Arc<PullMasks>,
    /// How many steps the call ran, this one included, once decided: what
    /// its state reads are keyed by (`SimulationState::steps_of`).
    steps_of_call: u64,
    /// What its parameters read: each argument's key, and its data
    /// once the call is made, or deciding reads it.
    arguments: Vec<CallArgument>,
    /// The call's memory: taken from the simulation by a step, which puts
    /// it back after; shared with it by a render, whose first write copies
    /// it.
    memory: Arc<CallMemory>,
    /// This pull's outputs that are not kept past it, held until their last
    /// reader ran. One the run hands over leaves when that last reader
    /// starts.
    transients: HashMap<OpIndex, TransientOutputs>,
    /// What the pull decided of each op.
    ops: Vec<OpDecision<'a>>,
    store_access: StoreAccess,
    /// Who reads what among the ops the run runs, once it starts; `None`
    /// while deciding, when an op run to compute what a plan reads releases
    /// and hands over nothing.
    readers: Option<RunReaders>,
    /// Once decided, it has work to do even when the op calling it does not
    /// run: a job to start, or in a step a sink to run - the simulation's
    /// state to write - its own or a call's it decided.
    has_work_of_its_own: bool,
    /// The keys of what the call depends on this pull (`read_leaf_keys`):
    /// `None` when one could not be read, as a stored value gone - which then
    /// fails the op reading it, and the pull.
    leaf_keys: Option<Vec<Key>>,
    /// Which of `leaf_keys` moved since the last step (`find_moved_leaves`).
    moved_leaves: Option<Vec<bool>>,
    /// Its output came from its memory, nothing decided (`reuse_if_settled`).
    reused: bool,
    /// Its run failed, or computed from what stands in for a pending op: it
    /// settles nothing (`record_step`).
    settles_nothing: bool,
    /// What each op it ran or planned warned of, located on the calls it
    /// crossed (`Pulled::Ready::warnings`).
    raised: Vec<Error>,
}

/// Who reads what among the ops a run runs (`run_readers`).
struct RunReaders {
    /// How each op reads its operands.
    readings: Vec<Reading>,
    /// By op, the last op the run runs reading it: after it ran, a transient
    /// output is dropped, and its memory free for the next op.
    last_reader: Vec<Option<OpIndex>>,
    /// By reader, the outputs, by op and output index, handed over to it. The
    /// run moves each out of its transients before that reader runs, which
    /// may then own it and write into it in place, when no earlier reader
    /// kept a reference to it (`225-Ownership and In-Place Writes.md`).
    handed_over_to: HashMap<OpIndex, Vec<(OpIndex, usize)>>,
}

/// What a pull of a call runs, and whether it steps the call's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum PullScope {
    /// The outputs and the sinks, the state stepped once.
    Step,
    /// The step half alone (`FunctionAnalysis::reachable_in_step_half`), the
    /// state stepped once: a step of the callee of a call at a rate of its
    /// own - a tick or a substep - or the first half of a step of a function
    /// stepped as halves (`FunctionAnalysis::steps_as_halves`).
    StepHalf,
    /// The outputs alone, the state untouched: a render, or the output half
    /// of a call at a rate of its own, its callee's steps run, or of a step
    /// stepped as halves, its step half run.
    Render,
}

impl PullScope {
    /// The scope of a pull of `kind` at the entry.
    pub(super) fn at_entry(kind: PullKind) -> Self {
        match kind {
            PullKind::Step => PullScope::Step,
            PullKind::Render => PullScope::Render,
        }
    }

    /// The scope of a call its caller, pulled in this scope, makes of `half`
    /// of its callee: a whole call steps its callee in a step half as in a
    /// step - its output may be read there (a state's seed).
    pub(super) fn of_call(self, half: CallHalf) -> Self {
        match (half, self) {
            (CallHalf::StepHalf, _) => PullScope::StepHalf,
            (CallHalf::Output, _) | (CallHalf::Whole, PullScope::Render) => PullScope::Render,
            (CallHalf::Whole, PullScope::Step | PullScope::StepHalf) => PullScope::Step,
        }
    }
}

/// How a pull asks the store, and what it publishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StoreAccess {
    /// Records the keys it asks for, and publishes what was asked for before
    /// (`CacheStore::get_and_record_ask`), and what
    /// `CallPull::keep_and_publish` publishes as it is made.
    Step,
    /// Only looks: what it asks for is its step's, or an export's that nobody
    /// asks for again.
    Render,
    /// Only looks, and publishes every output that may be kept: an
    /// executable's warm-up, whose ops' inputs are constants.
    WarmUp,
}

/// Whether deciding an op computed its key or kept the one it had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keyed {
    Afresh,
    Kept,
}

/// What a pull decided of one op.
#[derive(Default)]
pub(crate) struct OpDecision<'a> {
    pub(crate) status: OpStatus,
    /// The key of its own job, which it starts this pull: one not started
    /// yet, or due to be retried.
    job_to_start: Option<Key>,
    /// It stands in with what a job it started earlier gave, done since,
    /// which the run keeps as its output (`CallPull::stand_in`).
    stands_in_with_a_done_job: bool,
    /// What stands in for it is from before something it derives from was loading
    /// (`StandIn::Loading`): its readers then stand in too, never mixing it with what is current.
    stands_in_while_loading: bool,
    /// Its key was asked for in an earlier step: what its output is
    /// published on (`CacheStore::get_and_record_ask`).
    asked_before: bool,
    /// Its outputs under its status's key, as the store held them when
    /// the pull asked it.
    pub(crate) found: Option<Arc<KeyedOutputs>>,
    /// `ask_the_store` ran for it this pull, which it does once: for a root
    /// or an op whose plan gave its outputs as it is decided, for any other
    /// only when the pull is about to read it.
    consulted_store: bool,
    /// Whether this pull needed it, and ran it: what tells a cache hit from
    /// an op nothing asked for.
    need: Need,
    /// It ran, or took its job's result.
    executed: bool,
    /// The time in its `execute`, the calls it makes left out, in a profiled
    /// pull; zero unless it ran.
    self_cpu_time: Duration,
    /// The calls its plan decided: what its `execute` makes.
    calls: DecidedCalls<'a>,
    /// What its plan warned of, which its outputs carry.
    plan_warnings: Vec<Error>,
    /// The runs of states its outputs derive from this pull, whatever its
    /// status: what stands in for it must have been recorded under it.
    lineage: Lineage,
}

/// Whether a pull needs an op's output, and runs the op for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Need {
    #[default]
    NotNeeded,
    /// Wanted, or read by an op that runs, and at hand.
    Needed,
    /// To run: needed and not at hand, or starting a job.
    Runs,
}

impl OpDecision<'_> {
    /// What became of the op this pull, once it ran: what the counters and
    /// the profile both go by.
    fn outcome(&self) -> OpOutcome {
        match &self.status {
            _ if self.executed => OpOutcome::Executed,
            OpStatus::Failed(_) => OpOutcome::Failed,
            OpStatus::Pending | OpStatus::Previous(_) | OpStatus::Placeholder(_) => {
                OpOutcome::Pending
            }
            OpStatus::Current(_) => match self.need {
                // To run, and did not: the pull failed before it.
                Need::Runs => OpOutcome::Failed,
                Need::Needed => OpOutcome::CacheHit,
                Need::NotNeeded => OpOutcome::NotPulled,
            },
            OpStatus::Unkeyed => OpOutcome::NotPulled,
        }
    }
}

/// What an op's outputs are this pull. Pending is a status the pull keeps,
/// never something an op sees: an op with a pending input does not run.
#[derive(Debug, Clone, Default)]
pub(crate) enum OpStatus {
    /// Not keyed: unreachable this pull.
    #[default]
    Unkeyed,
    /// Its own, under its key.
    Current(Key),
    /// Its job, or an input's, is not done: its own outputs from before,
    /// under the key they were made with - its previous root output, or
    /// the store's.
    Previous(Key),
    /// Its job, or an input's, is not done, and it has no outputs from
    /// before: its placeholder, under the placeholder's key.
    Placeholder(Placeholder),
    /// Its job, an input's or a call's is not done, and nothing stands in
    /// for it: no key, never run.
    Pending,
    /// Its job failed, or an input's, or a call's: the pull fails with that
    /// error if it needs the op. A warm-up leaves a file read failing so, for
    /// the frame that needs it to run it again and report it.
    Failed(Error),
}

impl OpStatus {
    /// Its own key, when it is current: what the next step may keep
    /// (`CallPull::kept_key`).
    pub(crate) fn current_key(&self) -> Option<Key> {
        match self {
            OpStatus::Current(key) => Some(*key),
            OpStatus::Unkeyed
            | OpStatus::Previous(_)
            | OpStatus::Placeholder(_)
            | OpStatus::Pending
            | OpStatus::Failed(_) => None,
        }
    }

    /// What the op's readers key themselves on this pull: its own key, or
    /// that of what stands in for it.
    pub(crate) fn key(&self) -> Option<Key> {
        match self {
            OpStatus::Current(key) | OpStatus::Previous(key) => Some(*key),
            OpStatus::Placeholder(placeholder) => Some(placeholder.key()),
            OpStatus::Unkeyed | OpStatus::Pending | OpStatus::Failed(_) => None,
        }
    }
}

impl<'a> CallPull<'a> {
    pub(super) fn new(
        function: &'a LoadedFunction,
        path: CallPath,
        arguments: Vec<CallArgument>,
        memory: Arc<CallMemory>,
        store_access: StoreAccess,
        scope: PullScope,
        wanted_outputs: WantedOutputs,
    ) -> Self {
        Self {
            function,
            path,
            scope,
            wanted_outputs,
            masks: function.analysis.masks(scope, wanted_outputs),
            steps_of_call: 0,
            arguments,
            memory,
            transients: HashMap::new(),
            // Filled when it decides: a reused pull decides nothing.
            ops: Vec::new(),
            store_access,
            readers: None,
            has_work_of_its_own: false,
            leaf_keys: None,
            moved_leaves: None,
            reused: false,
            settles_nothing: false,
            raised: Vec::new(),
        }
    }

    /// Puts the call's memory back in the simulation, in a step, after that
    /// of the calls it decided and did not make, with what its step was
    /// (`record_step`). A render's is kept for the renders after it, unless
    /// it reused the step's.
    pub(super) fn put_back(mut self, mut state: StateAccess<'_>) {
        if let StateAccess::Render(state) = state {
            if !self.reused {
                state.keep_rendered_call_memory(self.path, self.memory);
            }
            return;
        }
        let mut unmade = Vec::new();
        for decision in &mut self.ops {
            unmade.extend(put_back_calls(
                mem::take(&mut decision.calls.calls),
                state.reborrow(),
            ));
        }
        self.record_step(state.read(), &unmade);
        if let StateAccess::Step(state) = state {
            // What a read lent and no update took: the step failed, or waits
            // on a job, before the update ran.
            let mut lost = false;
            for op in 0..self.function.function.code.operations.len() {
                if let Some(id) = self.lent_state(OpIndex(op))
                    && let Some(history) = state.states.history_mut(&self.path, id)
                {
                    lost |= history.return_lent() == LentReturn::Lost;
                }
            }
            // An entry its reader took, and the write never landed: what
            // the step wrote of the call's other states no longer agrees
            // with it - a pool's dead stack with its alive list - so the call
            // starts again, as a restart would, rather than going on from
            // states that disagree: in another run, which nothing from this
            // one stands in for.
            if lost {
                state.states.forget_call(&self.path);
            }
            let Self {
                path,
                mut memory,
                reused,
                ..
            } = self;
            if reused {
                // The calls under it, which it did not visit, stay.
                Arc::make_mut(&mut memory).reused_in_step = Some(state.step_count);
            }
            state.put_back_call_memory(path, memory);
        }
    }

    /// The state `op` lends its entry of, when it is a read lending it
    /// (`FunctionAnalysis::lends_its_entry`).
    fn lent_state(&self, op: OpIndex) -> Option<StateId> {
        match &self.function.function.code.operations[op.0] {
            Operation::StateRead(read) if self.function.analysis.lends_its_entry[op.0] => {
                Some(read.id)
            }
            _ => None,
        }
    }

    /// Runs a decided pull, and puts its memory back: its output.
    pub(super) fn run_and_put_back(
        mut self,
        executable: &LoadedExecutable,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<Pulled> {
        let ran = self.run(executable, state.reborrow(), shared);
        // What stands in for a pending op, here or in a call it made, moves
        // once the job is done.
        // TODO(Runtime) the stood-in flag is the whole pull's: a call put back
        // after another one stood in for a job settles nothing either, related
        // or not. Carry it per call (`stand_in`, `MadeCall`) if it ever costs.
        self.settles_nothing = ran.is_err() || shared.jobs.has_stood_in();
        if let Some(op_samples) = shared.op_samples.as_deref_mut() {
            match (self.reused, self.path.is_entry()) {
                (false, _) => op_samples.samples.extend(self.samples()),
                (true, true) => op_samples.entry_reused = true,
                (true, false) => op_samples
                    .reused_calls
                    .push(self.path.outermost_call_site()),
            }
        }
        self.raise_plan_warnings();
        // A step half makes no output.
        let output = ran.and_then(|()| match self.scope {
            PullScope::StepHalf => Ok(Pulled::Ready {
                outputs: vec![None; self.function.function.code.outputs.len()],
                warnings: deduplicated(mem::take(&mut self.raised)),
            }),
            PullScope::Step | PullScope::Render => self.outputs(shared),
        });
        // Kept even when the pull failed: what ran is still what the call
        // last made.
        self.put_back(state);
        output
    }

    /// Raises what each op's plan warned of, located on the call it is, if
    /// it is one: an op whose output was at hand, or that nothing it ran
    /// read - a call stepping its callee in a step half - made no output
    /// carrying it (`warnings_of`).
    fn raise_plan_warnings(&mut self) {
        let operations = &self.function.function.code.operations;
        for (decision, operation) in self.ops.iter().zip(operations) {
            if !decision.plan_warnings.is_empty() {
                (self.raised).extend(op_warnings(operation, decision.plan_warnings.clone()));
            }
        }
    }

    /// Runs the function's ops of constant inputs, into the executable's
    /// warm-up frame (`LoadedExecutable::warm_up`), and its calls when it `makes_calls`.
    /// The calls' memories go to `state`, where a frame finds them; its own
    /// goes, its path not being its own.
    pub(super) fn warm_up(
        mut self,
        executable: &'a LoadedExecutable,
        makes_calls: bool,
        state: &mut SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let function = self.function;
        let analysis = &function.analysis;
        let warmable = warmable_ops(&function.function, &analysis.calls_at_load, makes_calls);
        if !warmable.iter().any(|&warmable| warmable) {
            return Ok(());
        }
        let decided = warmable
            .iter()
            .zip(&analysis.reachable_in_step)
            .map(|(&warmable, &reachable)| warmable && reachable)
            .collect();
        self.masks = Arc::new(PullMasks {
            decided,
            wanted_roots: self.masks.wanted_roots.clone(),
        });
        let warmed = (|| {
            self.decide(executable, StateAccess::Step(&mut *state), shared)?;
            let wanted = |op: OpIndex| analysis.publishes[op.0] || analysis.is_root[op.0];
            let needs = self.walk_needs(wanted, true, self.ops.len(), state, shared);
            self.start_run(&needs, shared);
            for (index, need) in needs.into_iter().enumerate() {
                let op = OpIndex(index);
                if need != Need::Runs {
                    continue;
                }
                // An operand whose warm-up failed left this one cold too.
                if let Some(error) = self.failed_operand(op) {
                    self.ops[index].status = OpStatus::Failed(error);
                    continue;
                }
                match self.run_op(executable, StateAccess::Step(&mut *state), op, shared) {
                    Ok(()) => {}
                    // Left cold: the frame that needs it runs it, and reports it.
                    Err(error) if analysis.reads_files[index] => {
                        self.ops[index].status = OpStatus::Failed(error);
                    }
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        })();
        for decision in mem::take(&mut self.ops) {
            put_back_calls(decision.calls.calls, StateAccess::Step(&mut *state));
        }
        warmed
    }

    /// Decides every op its masks say it decides, in index order: an
    /// operand is decided before its consumer.
    pub(super) fn decide(
        &mut self,
        executable: &'a LoadedExecutable,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let _scope = tracing::info_span!("decide").entered();
        let function = &*self.function.function;
        let operations = &function.code.operations;
        self.ops = std::iter::repeat_with(OpDecision::default)
            .take(operations.len())
            .collect();
        let mut decided = 0;
        for (index, operation) in operations.iter().enumerate() {
            if self.masks.decided[index] {
                let kept = self
                    .decide_op(
                        executable,
                        OpIndex(index),
                        operation,
                        state.reborrow(),
                        shared,
                    )
                    .map_err(|error| {
                        op_failure(
                            function,
                            OpIndex(index),
                            operation,
                            OpDoing::Deciding,
                            error,
                        )
                    })?;
                if kept == Keyed::Afresh {
                    decided += 1;
                }
            }
        }
        shared.store.counters().add(Counter::OpsDecided, decided);
        self.hold_back_chains_that_cannot_land();
        self.has_work_of_its_own = self.find_work_of_its_own(state.read(), shared);
        Ok(())
    }

    /// Makes pending every op of a lending chain whose write will not land
    /// this pull, pending or failed: run, its first op would take the lent
    /// entry, which the write would then never give back - and an op of the
    /// chain another write reads, a pool's births feeding its counters, would
    /// let that write land alone. Held back, the chain's read puts its entry
    /// back at the end of the step (`put_back`), and every write reading the
    /// chain waits with it. A failed write still fails the pull.
    fn hold_back_chains_that_cannot_land(&mut self) {
        for chain in &self.function.analysis.lending_chains {
            let lands = match self.ops[chain.write.0].status {
                OpStatus::Pending | OpStatus::Failed(_) => false,
                OpStatus::Unkeyed
                | OpStatus::Current(_)
                | OpStatus::Previous(_)
                | OpStatus::Placeholder(_) => true,
            };
            if lands {
                continue;
            }
            for op in &chain.between {
                let decision = &mut self.ops[op.0];
                if !matches!(decision.status, OpStatus::Failed(_)) {
                    decision.status = OpStatus::Pending;
                    decision.job_to_start = None;
                }
            }
        }
    }

    /// `decide`, or on failure the memory put back. Nothing to decide when
    /// none of what the call depends on moved since a step that settled it
    /// (`reuse_if_settled`).
    pub(super) fn decided(
        mut self,
        executable: &'a LoadedExecutable,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<Self> {
        if let StateAccess::Step(simulation) = &mut state
            && self.scope != PullScope::Render
        {
            simulation.count_step(&self.path);
        }
        self.steps_of_call = state.read().steps_of(&self.path);
        self.leaf_keys = self.read_leaf_keys(shared).ok();
        if self.reuse_if_settled(state.read(), shared) {
            return Ok(self);
        }
        self.moved_leaves = self.find_moved_leaves();
        match self.decide(executable, state.reborrow(), shared) {
            Ok(()) => Ok(self),
            Err(error) => {
                self.put_back(state);
                Err(error)
            }
        }
    }

    /// Decides `op`'s status and key: what stands in for it when an input is
    /// pending; its job's status when it is a job; and for an op making calls,
    /// its plan and its calls. A root is asked for at once - adopting what
    /// another simulation published, publishing its own when asked again -
    /// and so is an op whose plan gave its outputs; any other op only when
    /// the pull is about to read it (`walk_needs`).
    fn decide_op(
        &mut self,
        executable: &'a LoadedExecutable,
        op: OpIndex,
        operation: &'a Operation,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<Keyed> {
        let mut keyed = Keyed::Afresh;
        // An op making calls settles its own once its plan is made, if it is.
        self.ops[op.0].lineage = if operation.makes_calls() {
            self.lineage_of_inputs(op)
                .join(self.remembered_plan_lineage(op))
        } else {
            self.lineage_of_inputs(op)
        };
        let (status, outputs) = match self.status_from_operands(op, state.read(), shared) {
            Some(status) => (status, None),
            None if operation.makes_calls() => {
                self.plan_op(executable, op, operation, state.reborrow(), shared)?
            }
            None => {
                match self.status_after_its_path(
                    executable,
                    op,
                    operation,
                    state.reborrow(),
                    shared,
                )? {
                    Some(status) => (status, None),
                    None => match self.kept_key(op, operation) {
                        Some(key) => {
                            keyed = Keyed::Kept;
                            (
                                self.status_under(op, operation, key, state.read(), shared),
                                None,
                            )
                        }
                        None if matches!(operation.key_kind(), Some(KeyKind::Output)) => {
                            self.run_while_deciding(executable, op, state.reborrow(), shared)?
                        }
                        None => {
                            let key = op_key(op, operation, &self.key_context(shared))?;
                            (
                                self.status_under(op, operation, key, state.read(), shared),
                                None,
                            )
                        }
                    },
                }
            }
        };
        self.ops[op.0].status = status;
        self.keep_root_output_in_this_lineage(op);
        if self.function.analysis.is_root[op.0] || outputs.is_some() {
            self.ask_the_store(op, state.read(), shared);
        }
        if let Some(outputs) = outputs {
            self.keep_planned_outputs(op, outputs, state.read(), shared)?;
        }
        Ok(keyed)
    }

    /// The status of `op`, making no call, under `key`: its job's for a job.
    fn status_under(
        &mut self,
        op: OpIndex,
        operation: &Operation,
        key: Key,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> OpStatus {
        match operation.runs_as() {
            RunsAs::Job(_) => self.job_status(op, key, state, shared),
            RunsAs::Inline(_) => OpStatus::Current(key),
        }
    }

    /// For an op keyed by its file's version, which is keyed by where its
    /// path points: runs what computes the path first, as a plan input is,
    /// and the status that gives it when that turned out pending.
    fn status_after_its_path(
        &mut self,
        executable: &LoadedExecutable,
        op: OpIndex,
        operation: &Operation,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<Option<OpStatus>> {
        let Some(KeyKind::FileVersion { path }) = operation.key_kind() else {
            return Ok(None);
        };
        let Some(producer) = path.op() else {
            return Ok(None);
        };
        self.materialize(executable, [producer], state.reborrow(), shared)?;
        Ok(self.status_from_operands(op, state.read(), shared))
    }

    /// A step pulls the wanted outputs and the sinks; a render, those outputs
    /// alone.
    /// Runs what is to run of the decided pull, and the calls with work of
    /// their own of an op that does not run.
    pub(super) fn run(
        &mut self,
        executable: &LoadedExecutable,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        if self.reused {
            return Ok(());
        }
        let _scope = tracing::info_span!("run").entered();
        let masks = Arc::clone(&self.masks);
        let wanted = |op: OpIndex| masks.wanted_roots[op.0];
        let needs = self.walk_needs(wanted, true, self.ops.len(), state.read(), shared);
        // An op of a lending chain is never published: one the run needs
        // without running it would be read from nowhere.
        if let Some(op) = (0..needs.len()).find(|&index| {
            needs[index] == Need::Needed
                && self.ops[index].status.key().is_some()
                && self.function.analysis.between_lent_entry_and_write[index]
                && !self.transients.contains_key(&OpIndex(index))
        }) {
            return Err(internal_error!(
                "the pull needs operation {op}, between a lent state entry and its write, without running it, but nothing keeps its output"
            ));
        }
        self.start_run(&needs, shared);
        for (decision, need) in self.ops.iter_mut().zip(needs) {
            decision.need = need;
        }
        let result = (|| {
            for index in 0..self.ops.len() {
                let op = OpIndex(index);
                if self.ops[index].need == Need::Runs {
                    self.run_op(executable, state.reborrow(), op, shared)?;
                } else if self.reading(op) == Reading::MakesItsCallsAlone {
                    self.make_calls_with_work(executable, state.reborrow(), op, shared)?;
                }
            }
            Ok(())
        })();
        // What a reader that did not run left behind.
        self.transients.clear();
        let cache_hits = self
            .ops
            .iter()
            .filter(|decision| decision.outcome() == OpOutcome::CacheHit)
            .count();
        shared
            .store
            .counters()
            .add(Counter::CacheHits, cache_hits as u64);
        result
    }

    /// Runs `op` as its status says, and drops what only it read.
    fn run_op(
        &mut self,
        executable: &LoadedExecutable,
        state: StateAccess<'_>,
        op: OpIndex,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let is_placeholder = matches!(self.ops[op.0].status, OpStatus::Placeholder(_));
        // An operand turned out pending as it ran: a call it made waits on a
        // job.
        if self.reads_pending_operand(op) && !is_placeholder {
            self.ops[op.0].status = OpStatus::Pending;
        } else {
            self.run_ready_op(executable, state, op, shared)?;
        }
        for operand in &self.function.analysis.operands[op.0] {
            if self.is_last_reader(op, *operand) {
                self.transients.remove(operand);
            }
        }
        Ok(())
    }

    /// Whether `reader` is the last op the run runs reading `op`; never while
    /// deciding.
    fn is_last_reader(&self, reader: OpIndex, op: OpIndex) -> bool {
        self.readers
            .as_ref()
            .is_some_and(|readers| readers.last_reader[op.0] == Some(reader))
    }

    /// How `op` reads its operands in the run; not at all while deciding.
    fn reading(&self, op: OpIndex) -> Reading {
        self.readers
            .as_ref()
            .map_or(Reading::NotRun, |readers| readers.readings[op.0])
    }

    /// Starts a run whose ops run as `needs` says: counts their readers, and
    /// releases what an op computed ahead to decide another left that none of
    /// them reads.
    fn start_run(&mut self, needs: &[Need], shared: &SharedContext<'_>) {
        let readings: Vec<Reading> = needs
            .iter()
            .enumerate()
            .map(|(index, &need)| {
                let op = OpIndex(index);
                if need == Need::Runs && self.reads_operands(op, shared) {
                    Reading::Executes
                } else if need != Need::Runs && self.ops[index].calls.have_work() {
                    Reading::MakesItsCallsAlone
                } else {
                    Reading::NotRun
                }
            })
            .collect();
        let analysis = &self.function.analysis;
        let may_hand_over = |op: OpIndex| !analysis.is_root[op.0] && !self.publishes(op);
        let readers = run_readers(
            &analysis.input_pins,
            &analysis.argument_pins,
            readings,
            may_hand_over,
        );
        self.transients
            .retain(|op, _| readers.last_reader[op.0].is_some());
        self.readers = Some(readers);
    }

    /// Whether an operand of `op` is pending.
    fn reads_pending_operand(&self, op: OpIndex) -> bool {
        self.function.analysis.operands[op.0]
            .iter()
            .any(|operand| matches!(self.ops[operand.0].status, OpStatus::Pending))
    }

    /// `op`'s status when an operand failed - failed too - or is pending -
    /// what stands in for it. And when an operand stands in while something
    /// loads, `op`'s own outputs from before, if it has some, rather than it
    /// run on that operand's old outputs beside the others' current ones: a
    /// frame never mixes two (an order sorted before a row was removed,
    /// gathering the column it was removed from). Only for an op keyed by its
    /// inputs alone (`KeyKind::Pure`): a state's read or write, a call, run
    /// as they always do. `None` when `op` runs on what its operands hold.
    fn status_from_operands(
        &mut self,
        op: OpIndex,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> Option<OpStatus> {
        if let Some(error) = self.failed_operand(op) {
            return Some(OpStatus::Failed(error));
        }
        if self.reads_pending_operand(op) {
            return Some(self.stand_in(op, state, shared, Duration::ZERO));
        }
        let is_pure = matches!(
            self.function.function.code.operations[op.0].key_kind(),
            Some(KeyKind::Pure)
        );
        if is_pure && self.reads_operand_standing_in_while_loading(op) {
            return self.previous_of_its_own(op, state, shared, Duration::ZERO);
        }
        None
    }

    /// Whether an operand of `op` stands in while something it derives from
    /// loads.
    fn reads_operand_standing_in_while_loading(&self, op: OpIndex) -> bool {
        self.function.analysis.operands[op.0]
            .iter()
            .any(|operand| self.ops[operand.0].stands_in_while_loading)
    }

    /// The error of `op`'s first operand that failed.
    fn failed_operand(&self, op: OpIndex) -> Option<Error> {
        self.first_failed_operand(op)
            .and_then(|operand| match &self.ops[operand.0].status {
                OpStatus::Failed(error) => Some(error.clone()),
                OpStatus::Unkeyed
                | OpStatus::Current(_)
                | OpStatus::Previous(_)
                | OpStatus::Placeholder(_)
                | OpStatus::Pending => None,
            })
    }

    fn first_failed_operand(&self, op: OpIndex) -> Option<OpIndex> {
        self.function.analysis.operands[op.0]
            .iter()
            .copied()
            .find(|operand| matches!(self.ops[operand.0].status, OpStatus::Failed(_)))
    }

    /// The op whose own failure `op`'s is: `op`, or the operand it took its
    /// error from (`failed_operand`), followed up.
    pub(super) fn failure_origin(&self, op: OpIndex) -> OpIndex {
        let mut origin = op;
        while let Some(operand) = self.first_failed_operand(origin) {
            origin = operand;
        }
        origin
    }

    /// The status of a job op whose own key is `key`: current when its
    /// output is in the store or its job is done - or will be once the run
    /// starts it, under an inline spawner - and otherwise what stands in for
    /// it, its job started by the run when it is not under way.
    fn job_status(
        &mut self,
        op: OpIndex,
        key: Key,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> OpStatus {
        // Another simulation's, or this one's from before a recompile: no
        // job needed.
        if let Some(found) = state.find_in(shared.store, key) {
            self.ops[op.0].found = Some(found);
            self.remember_key(op, key);
            return OpStatus::Current(key);
        }
        match shared.jobs.status(key) {
            JobStatus::Done(_) => OpStatus::Current(key),
            JobStatus::Failed(error) => OpStatus::Failed(error),
            JobStatus::Running => {
                let waited_on_for = shared.jobs.running_for(key).unwrap_or_default();
                self.stand_in(op, state, shared, waited_on_for)
            }
            JobStatus::NotStarted => match self.job_in_flight(op, shared) {
                JobInFlight::Running => {
                    let waited_on_for = self.memory.last_started_jobs[op.0]
                        .and_then(|started| shared.jobs.running_for(started.key))
                        .unwrap_or_default();
                    self.stand_in(op, state, shared, waited_on_for)
                }
                JobInFlight::Failed(error) => OpStatus::Failed(error),
                JobInFlight::None => {
                    self.ops[op.0].job_to_start = Some(key);
                    if shared.jobs.runs_jobs_at_once() {
                        OpStatus::Current(key)
                    } else {
                        self.stand_in(op, state, shared, Duration::ZERO)
                    }
                }
            },
        }
    }

    /// Where the last job `op` started is, when `op` keeps one job in flight
    /// (`JobSuccession::OneInFlight`) and the pull is `Live`: still running,
    /// `op` waits for it before it starts another; failed, `op` reports its
    /// failure, which no later pull would otherwise see, its key having moved
    /// on - the job table then retries it in its time.
    fn job_in_flight(&self, op: OpIndex, shared: &SharedContext<'_>) -> JobInFlight {
        if shared.jobs.mode != ModeKind::Live || !self.keeps_one_job_in_flight(op) {
            return JobInFlight::None;
        }
        // Started in another lineage, it still runs: the next one waits.
        match self.memory.last_started_jobs[op.0].map(|started| shared.jobs.status(started.key)) {
            Some(JobStatus::Running) => JobInFlight::Running,
            Some(JobStatus::Failed(error)) => JobInFlight::Failed(error),
            Some(JobStatus::Done(_) | JobStatus::NotStarted) | None => JobInFlight::None,
        }
    }

    /// Whether `op` is a job op keeping one job in flight
    /// (`JobSuccession::OneInFlight`).
    fn keeps_one_job_in_flight(&self, op: OpIndex) -> bool {
        self.function.function.code.operations[op.0].succession()
            == Some(JobSuccession::OneInFlight)
    }

    /// What stands in for `op`'s outputs while it is pending, and its key:
    /// in `Live`, its own outputs from before - the last job it started,
    /// done since, first - else its placeholder. Pending otherwise. Only
    /// what was recorded under the lineage `op` has now: from before a state
    /// it derives from started another run, it is that run's
    /// (`Lineage`). When something stands in, marks the pull stood in, and
    /// loading unless `op` keeps one job in flight and stands in with its last
    /// done job while the job it waits on has run for `waited_on_for`, still
    /// recent enough to count as a frame behind (`StandIn::of_a_done_job`).
    fn stand_in(
        &mut self,
        op: OpIndex,
        state: &SimulationState,
        shared: &SharedContext<'_>,
        waited_on_for: Duration,
    ) -> OpStatus {
        if shared.jobs.mode == ModeKind::Await {
            return OpStatus::Pending;
        }
        if let Some(previous) = self.previous_of_its_own(op, state, shared, waited_on_for) {
            return previous;
        }
        self.stood_in_while_loading(op, shared);
        match self.function.function.code.operations[op.0].placeholder_while_pending() {
            Some(placeholder) => OpStatus::Placeholder(placeholder),
            None => OpStatus::Pending,
        }
    }

    /// `op`'s own outputs from before, in `Live`, as `stand_in` takes them:
    /// the last job it started, done since, first.
    fn previous_of_its_own(
        &mut self,
        op: OpIndex,
        state: &SimulationState,
        shared: &SharedContext<'_>,
        waited_on_for: Duration,
    ) -> Option<OpStatus> {
        if shared.jobs.mode == ModeKind::Await {
            return None;
        }
        let lineage = self.ops[op.0].lineage;
        let of_this_lineage = |recorded: Option<KeyInLineage>| {
            recorded.filter(|recorded| recorded.lineage == lineage)
        };
        let jobs = [
            self.memory.last_started_jobs[op.0],
            self.memory.last_done_jobs[op.0],
        ];
        for job in jobs.into_iter().filter_map(of_this_lineage) {
            if let JobStatus::Done(outputs) = shared.jobs.status(job.key) {
                if self.memory.last_done_jobs[op.0] != Some(job) {
                    Arc::make_mut(&mut self.memory).last_done_jobs[op.0] = Some(job);
                }
                self.ops[op.0].found = Some(Arc::new(KeyedOutputs {
                    key: job.key,
                    outputs: outputs.iter().cloned().map(Some).collect(),
                    warnings: Vec::new(),
                }));
                self.ops[op.0].stands_in_with_a_done_job = true;
                let stand_in =
                    StandIn::of_a_done_job(self.keeps_one_job_in_flight(op), waited_on_for);
                if stand_in == StandIn::Lagging {
                    shared.jobs.mark_stood_in(StandIn::Lagging);
                } else {
                    self.stood_in_while_loading(op, shared);
                }
                return Some(OpStatus::Previous(job.key));
            }
        }
        if let Some(previous) = self.root_output_of_this_lineage(op) {
            let key = previous.key;
            self.stood_in_while_loading(op, shared);
            return Some(OpStatus::Previous(key));
        }
        if let Some(recorded) = of_this_lineage(self.memory.last_output_keys[op.0])
            && let Some(found) = state.find_in(shared.store, recorded.key)
        {
            self.ops[op.0].found = Some(found);
            self.stood_in_while_loading(op, shared);
            return Some(OpStatus::Previous(recorded.key));
        }
        None
    }

    /// Records that what stands in for `op` is from before something loading:
    /// for its readers to stand in too, but for an op keeping one job in
    /// flight, a frame behind by design, which they read as it is.
    fn stood_in_while_loading(&mut self, op: OpIndex, shared: &SharedContext<'_>) {
        shared.jobs.mark_stood_in(StandIn::Loading);
        self.ops[op.0].stands_in_while_loading = !self.keeps_one_job_in_flight(op);
    }

    /// `op`'s root output, when it was kept under the lineage `op` has now.
    fn root_output_of_this_lineage(&self, op: OpIndex) -> Option<&Arc<KeyedOutputs>> {
        self.memory.root_outputs[op.0]
            .as_ref()
            .filter(|_| self.memory.root_output_lineages[op.0] == self.ops[op.0].lineage)
    }

    /// The runs of states what feeds `op`'s input pins derives from.
    fn lineage_of_inputs(&self, op: OpIndex) -> Lineage {
        Lineage::join_all(
            self.function.analysis.input_pins[op.0]
                .iter()
                .map(|&from| self.lineage_of(from)),
        )
    }

    /// The runs of states what `from` holds this pull derives from.
    fn lineage_of(&self, from: Operand) -> Lineage {
        match from {
            Operand::Op { op, .. } => self.ops[op.0].lineage,
            Operand::Parameter(parameter) => self
                .arguments
                .get(parameter)
                .map_or_else(Lineage::default, |argument| argument.lineage),
            Operand::Constant(_) | Operand::Stored(_) => Lineage::default(),
        }
    }

    /// The lineage of the parts of `op`'s plan, as last decided.
    fn remembered_plan_lineage(&self, op: OpIndex) -> Lineage {
        Lineage::join_all(self.memory.plan_lineages[op.0].iter().copied())
    }

    /// Gives `op`, which makes calls, its lineage: its inputs', and its
    /// plan's `parts` - what the plan read itself, then each call - those
    /// left undecided (`None`) as they were last decided, which they then
    /// still are: a call is decided again before its state moves.
    pub(super) fn settle_plan_lineage(&mut self, op: OpIndex, parts: Vec<Option<Lineage>>) {
        let remembered = &self.memory.plan_lineages[op.0];
        let parts: Vec<Lineage> = (parts.into_iter().enumerate())
            .map(|(index, part)| {
                part.unwrap_or_else(|| remembered.get(index).copied().unwrap_or_default())
            })
            .collect();
        self.ops[op.0].lineage =
            (self.lineage_of_inputs(op)).join(Lineage::join_all(parts.iter().copied()));
        if *remembered != parts {
            Arc::make_mut(&mut self.memory).plan_lineages[op.0] = parts;
        }
    }

    /// The lineage of the call's outputs it computes, once decided.
    pub(super) fn lineage_of_outputs(&self) -> Lineage {
        let outputs = (self.function.function.code.outputs.iter().enumerate())
            .filter(|(index, _)| self.wanted_outputs.contains(*index));
        Lineage::join_all(outputs.map(|(_, output)| match output.from {
            // A reused pull decided nothing: its output op is as it kept it.
            Operand::Op { op, .. } if self.reused => self.memory.root_output_lineages[op.0],
            from => self.lineage_of(from),
        }))
    }

    /// Notes `key` as the one `op` last had an output of its own under, in
    /// its lineage: written only when it moved, so a render reading the
    /// step's memory copies it only then.
    fn remember_key(&mut self, op: OpIndex, key: Key) {
        let recorded = Some(KeyInLineage {
            key,
            lineage: self.ops[op.0].lineage,
        });
        if self.memory.last_output_keys[op.0] != recorded {
            Arc::make_mut(&mut self.memory).last_output_keys[op.0] = recorded;
        }
    }

    /// The lineage `root`, a root, has this pull: as it kept it, in a pull
    /// that reused its call without deciding it.
    fn root_lineage(&self, root: OpIndex) -> Lineage {
        self.ops
            .get(root.0)
            .map_or(self.memory.root_output_lineages[root.0], |decision| {
                decision.lineage
            })
    }

    /// Moves `op`'s root output to the lineage `op` has now when it is
    /// current under the same key: the same outputs, which it then does not
    /// run again, made in another lineage.
    fn keep_root_output_in_this_lineage(&mut self, op: OpIndex) {
        let lineage = self.ops[op.0].lineage;
        let kept_under_its_key = self.memory.root_outputs[op.0]
            .as_ref()
            .is_some_and(|kept| Some(kept.key) == self.ops[op.0].status.current_key());
        if kept_under_its_key && self.memory.root_output_lineages[op.0] != lineage {
            Arc::make_mut(&mut self.memory).root_output_lineages[op.0] = lineage;
        }
    }

    /// Keeps `outputs` as `op`'s root output, in its lineage.
    pub(super) fn keep_root_output(&mut self, op: OpIndex, outputs: Arc<KeyedOutputs>) {
        let lineage = self.root_lineage(op);
        let memory = Arc::make_mut(&mut self.memory);
        memory.root_outputs[op.0] = Some(outputs);
        memory.root_output_lineages[op.0] = lineage;
    }

    /// Asks the store for `op`'s key, when its output may be kept: notes
    /// whether it was asked for before, keeps what it holds in the working
    /// set, and adopts or publishes a root's. A render or a warm-up only
    /// looks, and publishes no op output.
    fn ask_the_store(
        &mut self,
        op: OpIndex,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) {
        let index = op.0;
        if mem::replace(&mut self.ops[index].consulted_store, true) {
            return;
        }
        let (Some(key), true) = (self.ops[index].status.key(), self.publishes(op)) else {
            return;
        };
        let (published, asked_before) = self.look_up(key, state, shared);
        self.ops[index].asked_before = asked_before;
        if let Some(published) = &published {
            self.ops[index].found = Some(published.clone());
            if matches!(self.ops[index].status, OpStatus::Current(_)) {
                self.remember_key(op, key);
            }
        }
        if self.function.analysis.is_root[index] {
            self.settle_root(op, key, published, asked_before, state, shared);
        }
    }

    /// What the store holds under `key`, held in the working set, and
    /// whether a step asked for it before: a step records the ask, a render
    /// or a warm-up only looks.
    fn look_up(
        &self,
        key: Key,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> (Option<Arc<KeyedOutputs>>, bool) {
        match self.store_access {
            StoreAccess::Step => {
                let (published, asked) = state.find_and_record_ask_in(shared.store, key);
                (published, asked == KeyAsked::Again)
            }
            StoreAccess::Render | StoreAccess::WarmUp => (state.find_in(shared.store, key), false),
        }
    }

    /// A root under `key`, once the store was asked for it: adopts what
    /// another simulation published, or publishes its own when asked again.
    fn settle_root(
        &mut self,
        root: OpIndex,
        key: Key,
        published: Option<Arc<KeyedOutputs>>,
        asked_before: bool,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) {
        match published {
            Some(published) => self.adopt_published_root(root, published),
            None if asked_before => self.publish_own_root(root, key, state, shared),
            None => {}
        }
    }

    /// Takes what another simulation, or this call before a recompile,
    /// published under the root's key.
    fn adopt_published_root(&mut self, root: OpIndex, published: Arc<KeyedOutputs>) {
        if self.memory.root_outputs[root.0]
            .as_ref()
            .is_none_or(|outputs| outputs.key != published.key)
            || self.memory.root_output_lineages[root.0] != self.root_lineage(root)
        {
            self.keep_root_output(root, published);
        }
    }

    /// Publishes the root's own output under `key`, asked for again: a root
    /// does not run while its output is at hand, so its execution alone
    /// would never publish it.
    fn publish_own_root(
        &self,
        root: OpIndex,
        key: Key,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) {
        if let Some(own) = &self.memory.root_outputs[root.0]
            && own.key == key
        {
            state.publish(shared.frame, own.clone(), self.function.retention_of(root));
        }
    }

    /// Which of the first `until` ops run so that the `wanted` ones are at
    /// hand: a `wanted` op whose output is not - or that failed, to report
    /// it - then each operand of something that runs and reads them whose
    /// output is not at hand either. With `jobs`, also an op starting a job,
    /// and the operands of an op whose calls have work of their own, which
    /// the pull makes for it. A consumer comes after its operands, so one
    /// walk back from the end decides it; an output at hand cuts its whole
    /// upstream, and so does what stands in for a pending op. Which ops are
    /// needed though at hand comes with it.
    fn walk_needs(
        &mut self,
        wanted: impl Fn(OpIndex) -> bool,
        jobs: bool,
        until: usize,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> Vec<Need> {
        let analysis = &self.function.analysis;
        let mut needs = vec![Need::NotNeeded; until];
        let need = |need: &mut Need| {
            if *need == Need::NotNeeded {
                *need = Need::Needed;
            }
        };
        for index in (0..until).rev() {
            let op = OpIndex(index);
            if jobs && self.ops[index].job_to_start.is_some() {
                needs[index] = Need::Runs;
            }
            if wanted(op) {
                let is_missing = match &self.ops[index].status {
                    OpStatus::Failed(_) => true,
                    OpStatus::Unkeyed | OpStatus::Pending => false,
                    OpStatus::Current(_) | OpStatus::Previous(_) | OpStatus::Placeholder(_) => {
                        !self.output_at_hand(op, state, shared)
                    }
                };
                if is_missing {
                    needs[index] = Need::Runs;
                } else {
                    need(&mut needs[index]);
                }
            }
            let runs = needs[index] == Need::Runs && self.reads_operands(op, shared);
            let makes_calls_with_work =
                jobs && needs[index] != Need::Runs && self.ops[index].calls.have_work();
            if !runs && !makes_calls_with_work {
                continue;
            }
            for &operand in &analysis.operands[index] {
                if self.ops[operand.0].status.key().is_some()
                    && !self.output_at_hand(operand, state, shared)
                {
                    needs[operand.0] = Need::Runs;
                } else {
                    need(&mut needs[operand.0]);
                }
            }
        }
        needs
    }

    /// Whether an op this pull decides reads `op`'s output at `output`, or a
    /// wanted output of the function returns it: which of a call's outputs
    /// its callee computes (`decide_call`).
    fn reads_output(&self, op: OpIndex, output: usize) -> bool {
        self.function.analysis.output_readers[op.0]
            .iter()
            .any(|&(read, reader)| {
                read == output
                    && match reader {
                        OutputReader::Op(reader) => self.masks.decided[reader.0],
                        // A step half returns nothing.
                        OutputReader::DataFunctionOutput(index) => {
                            self.scope != PullScope::StepHalf && self.wanted_outputs.contains(index)
                        }
                    }
            })
    }

    /// What became of each op of this pull, for a profiled pull: once
    /// [`Self::run`] ran.
    pub(super) fn samples(&self) -> impl Iterator<Item = OpSample> + '_ {
        let outermost = self.path.outermost_call_site();
        self.ops
            .iter()
            .zip(&self.function.function.code.operations)
            .enumerate()
            .map(move |(index, (decision, operation))| OpSample {
                id: self.op_call_id(OpIndex(index)),
                kind: OperationKind::from(operation),
                outcome: decision.outcome(),
                call_site: outermost
                    .or(operation.call_site().map(UiNodePath::outermost))
                    .or_else(|| self.function.function.origins.get(index)?.ui_node),
                self_cpu_time: decision.self_cpu_time,
                // Back a frame or two later (`Runtime::poll_profiles`).
                gpu_time: None,
            })
    }

    fn op_call_id(&self, op: OpIndex) -> OpCallId {
        OpCallId {
            function: self.function.id,
            op,
            call_path: self.path.clone(),
        }
    }

    /// Whether running `op` reads its operands: to compute its outputs, or
    /// to start its job. Not to take a job's result, nor to stand in.
    fn reads_operands(&self, op: OpIndex, shared: &SharedContext<'_>) -> bool {
        if self.ops[op.0].job_to_start.is_some() {
            return true;
        }
        match &self.ops[op.0].status {
            OpStatus::Current(key) => {
                !(self.function.function.code.operations[op.0].is_job()
                    && matches!(shared.jobs.status(*key), JobStatus::Done(_)))
            }
            OpStatus::Unkeyed
            | OpStatus::Previous(_)
            | OpStatus::Placeholder(_)
            | OpStatus::Pending
            | OpStatus::Failed(_) => false,
        }
    }

    /// Whether `op`'s output under its key is at hand: what stands in for
    /// it from before, one this pull made, or one kept past the pull (the
    /// lookup an op reading it makes, `PinResolver`). The store is asked for
    /// it first, once: the pull asks for an op only when it reads it.
    fn output_at_hand(
        &mut self,
        op: OpIndex,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> bool {
        self.ask_the_store(op, state, shared);
        self.holds_output(op)
    }

    /// `output_at_hand`, the store already asked.
    fn holds_output(&self, op: OpIndex) -> bool {
        matches!(self.ops[op.0].status, OpStatus::Previous(_))
            || self.transients.contains_key(&op)
            || kept_outputs(op, &self.ops, &self.memory.root_outputs).is_some()
    }

    /// Whether `op`'s output may be kept in the store: the analysis's say, or
    /// a placeholder, which any pull may show.
    fn publishes(&self, op: OpIndex) -> bool {
        self.function.analysis.publishes[op.0]
            || matches!(self.ops[op.0].status, OpStatus::Placeholder(_))
    }

    /// What the pull's ops read, the stored values `shared` has among them.
    fn inputs<'b, 's: 'b>(&'b self, shared: &SharedContext<'s>) -> PinResolver<'b> {
        PinResolver {
            transients: &self.transients,
            root_outputs: &self.memory.root_outputs,
            ops: &self.ops,
            constants: &self.function.function.code.constants,
            constant_keys: &self.function.constant_keys,
            stored_reads: &self.function.function.code.stored_reads,
            arguments: &self.arguments,
            values: shared.values,
        }
    }

    fn key_context<'b, 's: 'b>(&'b self, shared: &SharedContext<'s>) -> KeyContext<'b> {
        KeyContext {
            inputs: self.inputs(shared),
            kind_and_configuration_keys: &self.function.kind_and_configuration_keys,
            input_pins: &self.function.analysis.input_pins,
            steps_of_call: self.steps_of_call,
            files: shared.files,
            tables: shared.tables,
        }
    }

    /// The call's outputs, one per output of its function, those it does not
    /// want `None`, and what it raised; pending when a wanted one is.
    pub(super) fn outputs(&mut self, shared: &SharedContext<'_>) -> Result<Pulled> {
        let mut outputs = Vec::with_capacity(self.function.function.code.outputs.len());
        for (index, from) in self.function.function.code.output_pins().enumerate() {
            if !self.wanted_outputs.contains(index) {
                outputs.push(None);
                continue;
            }
            match self.output(from, shared)? {
                Some(output) => outputs.push(Some(output)),
                None => return Ok(Pulled::Pending),
            }
        }
        Ok(Pulled::Ready {
            outputs,
            warnings: deduplicated(mem::take(&mut self.raised)),
        })
    }

    /// The output returning what `from` holds, with its key and what
    /// degrades it: an op's, or a source's - an argument passed through, a
    /// constant. An output op that is pending shows, in `Live`, its previous
    /// output when it has one; `None` when it has none.
    fn output(&self, from: Operand, shared: &SharedContext<'_>) -> Result<Option<PulledOutput>> {
        Ok(match from {
            Operand::Op { op, output } => {
                // A reused pull decided nothing: its output op is current.
                let is_pending = !self.reused && matches!(self.ops[op.0].status, OpStatus::Pending);
                let outputs = if is_pending {
                    match self.root_output_of_this_lineage(op) {
                        Some(previous) if shared.jobs.mode == ModeKind::Live => {
                            shared.jobs.mark_stood_in(StandIn::Loading);
                            previous
                        }
                        Some(_) | None => return Ok(None),
                    }
                } else {
                    self.memory.root_outputs[op.0]
                        .as_ref()
                        .internal_context("the call's output op kept no output")?
                };
                let data = outputs.output(op, output)?.clone();
                Some(PulledOutput {
                    data: KeyedData {
                        key: outputs.key.of_output(output),
                        data,
                    },
                    warnings: outputs.warnings.clone(),
                })
            }
            Operand::Constant(_) | Operand::Parameter(_) | Operand::Stored(_) => {
                Some(PulledOutput {
                    data: self.inputs(shared).resolve_keyed(from)?,
                    warnings: Vec::new(),
                })
            }
        })
    }
}

/// Where the last job of a job op keeping one in flight is, for a `Live`
/// pull deciding whether to start the next (`CallPull::job_in_flight`).
enum JobInFlight {
    Running,
    Failed(Error),
    /// Done, or no job to wait for: the next one starts.
    None,
}

/// How an op reads its operands in a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// It does not run, nor are its calls made.
    NotRun,
    /// It runs, and reads its operands.
    Executes,
    /// It does not run, but the run makes its calls with work of their own,
    /// which read the pins it passes them.
    MakesItsCallsAlone,
}

/// `RunReaders` of ops reading as `readings` says: one that executes reads
/// its `input_pins`, one whose calls are made alone the `argument_pins` it
/// passes them. An output is handed over to its last reader when that one
/// executes, reads it on one pin alone - else it would write what it reads -
/// and `may_hand_over` its op: neither kept past the pull nor a root's.
fn run_readers(
    input_pins: &[Vec<Operand>],
    argument_pins: &[Vec<Operand>],
    readings: Vec<Reading>,
    may_hand_over: impl Fn(OpIndex) -> bool,
) -> RunReaders {
    let mut last_reader = vec![None; input_pins.len()];
    let mut output_last_reader: HashMap<(OpIndex, usize), (OpIndex, Reading)> = HashMap::new();
    for (index, &reading) in readings.iter().enumerate() {
        let pins = match reading {
            Reading::NotRun => continue,
            Reading::Executes => &input_pins[index],
            Reading::MakesItsCallsAlone => &argument_pins[index],
        };
        let reader = OpIndex(index);
        for &from in pins {
            if let Operand::Op { op, output } = from {
                last_reader[op.0] = Some(reader);
                output_last_reader.insert((op, output), (reader, reading));
            }
        }
    }
    let mut handed_over_to: HashMap<OpIndex, Vec<(OpIndex, usize)>> = HashMap::new();
    for ((op, output), (reader, reading)) in output_last_reader {
        let reading_pins = input_pins[reader.0]
            .iter()
            .filter(|&&from| from == Operand::Op { op, output })
            .count();
        if reading == Reading::Executes && reading_pins == 1 && may_hand_over(op) {
            handed_over_to.entry(reader).or_default().push((op, output));
        }
    }
    RunReaders {
        readings,
        last_reader,
        handed_over_to,
    }
}

/// `error`, which `operation`, `function`'s op `op`, failed with while
/// `doing` it: the op named by its label (whichever placement of `function`
/// compiled first gave it), and located on the UiNode that placed it when it
/// is a call - by its call site, never by the origins every placement of
/// `function` shares. Each call on the route adds its own, so the caller
/// finds every UiNode the error went through, the outermost last.
pub(super) fn op_failure(
    function: &DataFunction,
    op: OpIndex,
    operation: &Operation,
    doing: OpDoing,
    error: Error,
) -> Error {
    let label = function.label(op).unwrap_or_else(|| operation.into());
    let error = error.context(match doing {
        OpDoing::Deciding => format!("deciding operation \"{label}\""),
        OpDoing::Running => format!("Operation \"{label}\" failed"),
    });
    located(operation, error)
}

/// `warnings`, which `operation` raised or its callees did, located as
/// `op_failure` locates an error.
pub(super) fn op_warnings(operation: &Operation, warnings: Vec<Error>) -> Vec<Error> {
    (warnings.into_iter())
        .map(|warning| located(operation, warning))
        .collect()
}

/// `error`, which `operation` or a function it calls failed or warned
/// with, located on the UiNode that placed it when it is a call - once,
/// whether it crosses the call deciding it or running it - so the caller
/// finds every UiNode it went through, the outermost last.
pub(super) fn located(operation: &Operation, error: Error) -> Error {
    match operation.call_site().map(UiNodePath::outermost) {
        Some(node) if error.find_all::<AuthoredId>().last() != Some(&&node) => error.attach(node),
        Some(_) | None => error,
    }
}

/// What an op was doing when it failed (`op_failure`).
#[derive(Debug, Clone, Copy)]
pub(super) enum OpDoing {
    Deciding,
    Running,
}

/// The ops instantiation may run: warmable kinds whose inputs are all
/// constants or other such ops, and which call nothing, or functions that can
/// run at load when the warm-up `makes_calls`. In index order, so an op's
/// inputs are classified before it.
pub(super) fn warmable_ops(
    function: &DataFunction,
    calls_at_load: &[CallsAtLoad],
    makes_calls: bool,
) -> Vec<bool> {
    let mut warmable = vec![false; function.code.operations.len()];
    for (index, operation) in function.code.operations.iter().enumerate() {
        let calls_run = match calls_at_load[index] {
            CallsAtLoad::NoCall => true,
            CallsAtLoad::CanRun => makes_calls,
            CallsAtLoad::NeedAFrame => false,
        };
        warmable[index] = operation.is_warmable()
            && calls_run
            && operation.inputs().iter().all(|from| match from {
                Operand::Op { op, .. } => warmable[op.0],
                Operand::Constant(_) => true,
                Operand::Parameter(_) | Operand::Stored(_) => false,
            });
    }
    warmable
}

/// `warnings`, each once: two operands degraded by the same upstream cause
/// both carry it, and without this a chain of diamonds would double it at
/// each one.
pub(crate) fn deduplicated(warnings: Vec<Error>) -> Vec<Error> {
    // Nothing to compare: what most ops have, and formatting is not free.
    if warnings.len() < 2 {
        return warnings;
    }
    let mut seen = HashSet::new();
    warnings
        .into_iter()
        .filter(|warning| seen.insert(format!("{warning:?}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(op: usize) -> Operand {
        Operand::Op {
            op: OpIndex(op),
            output: 0,
        }
    }

    fn readers_of(input_pins: &[Vec<Operand>], readings: &[Reading]) -> RunReaders {
        run_readers(input_pins, input_pins, readings.to_vec(), |_| true)
    }

    fn read_output(op: usize, output: usize) -> Operand {
        Operand::Op {
            op: OpIndex(op),
            output,
        }
    }

    /// Per output, not per op: the other output's reader running after it
    /// does not keep the first from its own last reader.
    #[test]
    fn each_output_goes_to_its_own_last_reader() {
        let pins = [vec![], vec![read_output(0, 0)], vec![read_output(0, 1)]];
        let readers = readers_of(&pins, &[Reading::Executes; 3]);
        assert_eq!(readers.handed_over_to[&OpIndex(1)], [(OpIndex(0), 0)]);
        assert_eq!(readers.handed_over_to[&OpIndex(2)], [(OpIndex(0), 1)]);
    }

    #[test]
    fn an_output_goes_to_its_last_reader_that_runs() {
        let pins = [vec![], vec![read(0)], vec![read(0)]];
        let readers = readers_of(
            &pins,
            &[Reading::Executes, Reading::Executes, Reading::NotRun],
        );
        assert_eq!(readers.last_reader[0], Some(OpIndex(1)));
        assert_eq!(readers.handed_over_to[&OpIndex(1)], [(OpIndex(0), 0)]);
    }

    /// One pin would be written while the other reads it.
    #[test]
    fn an_output_read_on_two_pins_of_its_last_reader_is_not_handed_over() {
        let pins = [vec![], vec![read(0), read(0)]];
        let readers = readers_of(&pins, &[Reading::Executes, Reading::Executes]);
        assert_eq!(readers.last_reader[0], Some(OpIndex(1)));
        assert!(readers.handed_over_to.is_empty());
    }

    /// Its calls read the output as the run makes them, after the executing
    /// reader: that one must not take it.
    #[test]
    fn an_output_whose_last_reader_makes_its_calls_alone_is_not_handed_over() {
        let pins = [vec![], vec![read(0)], vec![read(0)]];
        let reading = [
            Reading::Executes,
            Reading::Executes,
            Reading::MakesItsCallsAlone,
        ];
        let readers = readers_of(&pins, &reading);
        assert_eq!(readers.last_reader[0], Some(OpIndex(2)));
        assert!(readers.handed_over_to.is_empty());
    }
}
