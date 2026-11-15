// TODO(Runtime) every per-op table here is a `Vec` indexed by `op.0`, sized to
// the function's operations: an `OpTable<T>` indexed by `OpIndex` would hold
// that invariant in one place, and this `expect` would go.
#![expect(
    clippy::indexing_slicing,
    reason = "a per-op table is sized to its function's operations, and an `OpIndex` is one of them"
)]

use super::loaded_function::{CallsAtLoad, LoadedFunction};
use super::state::{CallMemory, CallPath, PullKind, SimulationState, StateAccess};
use super::{CallScope, LoadedModule, PredictedOutput, Pulled, PulledOutput};
use crate::counters::Counter;
use crate::gpu::cache_store::KeyAsked;
use crate::gpu::frame_encoder::RunningOp;
use crate::graph::key_pass::{
    KeyContext, PredictedArgument, PredictedCall, PredictedCalls, op_key, with_callee_leaves,
};
use crate::graph::op_inputs::{CallArguments, kept_outputs};
use crate::jobs::{JobStatus, ModeKind, Placeholder};
use crate::op_profiler::{OpCallId, OpOutcome, OpSample};
use crate::operations::prelude::OperationKind;
use crate::prelude::*;
use std::borrow::Cow;
use std::collections::HashSet;
use std::time::Duration;
use utils::lock;
use web_time::Instant;

/// One pull of one call: its keys and its transients, which live only as
/// long as the pull. Every op's key and status is decided before the first
/// op runs - what a job not done, or a call to a function waiting on one,
/// leaves in its place included - so the store is asked once, and the ops
/// run once, in index order (`228-Async Ops as Jobs.md`).
pub(super) struct CallPull<'a> {
    function: &'a LoadedFunction,
    path: CallPath,
    arguments: CallArguments<'a>,
    /// The call's memory: taken from the simulation by a step, which puts
    /// it back after; read by a render or a prediction, copied on their
    /// first write, which they drop.
    memory: Cow<'a, CallMemory>,
    /// This pull's outputs that are not kept past it, held until their last
    /// reader ran. One the plan hands over leaves when that last reader
    /// starts.
    transients: HashMap<OpIndex, TransientOutputs>,
    /// What the pull decided of each op.
    ops: Vec<OpPull>,
    /// Something this pull computes from stands in for a pending op.
    loading: bool,
}

/// What a pull decided of one op.
#[derive(Default)]
pub(crate) struct OpPull {
    pub(crate) status: OpStatus,
    /// The key of its own job, which it starts this pull: one not started
    /// yet, or due to be retried.
    job_to_start: Option<Key>,
    /// A function the op calls starts a job this pull: the op runs, to
    /// make the call, even when its output is at hand.
    calls_start_jobs: bool,
    /// The op's key says less than what it computes from: it calls
    /// functions running jobs, and which ones depends on what runs before
    /// it. Never found, never published: it runs every pull, and so does
    /// what reads it.
    volatile: bool,
    /// Its key was asked for in an earlier step: what its output is
    /// published on (`CacheStore::get_and_record_ask`).
    asked_before: bool,
    /// Its outputs under its status's key, as the store held them when
    /// the pull asked it.
    pub(crate) found: Option<Arc<KeyedOutputs>>,
    /// Whether this pull needed it, and ran it: what tells a cache hit from
    /// an op nothing asked for.
    decision: OpDecision,
    /// It ran, or took its job's result.
    executed: bool,
    /// The time in its `execute`, the calls it makes left out, in a profiled
    /// pull; zero unless it ran.
    self_cpu_time: Duration,
}

/// Whether a pull needs an op's output, and runs the op for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum OpDecision {
    #[default]
    NotNeeded,
    /// Wanted, or read by an op that runs, and at hand.
    Needed,
    /// To run: needed and not at hand, or starting a job.
    Runs,
}

impl OpPull {
    /// What became of the op this pull, once it ran: what the counters and
    /// the profile both go by.
    fn outcome(&self) -> OpOutcome {
        match &self.status {
            _ if self.executed => OpOutcome::Executed,
            OpStatus::Failed(_) => OpOutcome::Failed,
            OpStatus::Pending | OpStatus::Previous(_) | OpStatus::Placeholder(_) => {
                OpOutcome::Pending
            }
            OpStatus::Current(_) => match self.decision {
                // To run, and did not: the pull failed before it.
                OpDecision::Runs => OpOutcome::Failed,
                OpDecision::Needed => OpOutcome::CacheHit,
                OpDecision::NotNeeded => OpOutcome::NotPulled,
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
    /// Its job failed, or an input's: the pull fails with that error if it
    /// needs the op. A warm-up leaves a file read failing so, for the frame
    /// that needs it to run it again and report it.
    Failed(Error),
}

impl OpStatus {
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
        arguments: CallArguments<'a>,
        memory: Cow<'a, CallMemory>,
    ) -> Self {
        let op_count = function.function.operations.len();
        Self {
            function,
            path,
            arguments,
            memory,
            transients: HashMap::new(),
            ops: std::iter::repeat_with(OpPull::default)
                .take(op_count)
                .collect(),
            loading: false,
        }
    }

    /// The call's memory, for a step to put back in the simulation.
    pub(super) fn into_memory(self) -> Cow<'a, CallMemory> {
        self.memory
    }

    /// Runs the function's ops of constant inputs, into the module's warm-up
    /// frame (`LoadedModule::warm_up`), and its calls when it `makes_calls`.
    pub(super) fn warm_up(
        mut self,
        module: &LoadedModule,
        makes_calls: bool,
        state: &mut SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let function = self.function;
        let plan = &function.plan;
        let warmable = warmable_ops(&function.function, &plan.calls_at_load, makes_calls);
        if !warmable.iter().any(|&warmable| warmable) {
            return Ok(());
        }
        self.compute_keys(
            module,
            |op| warmable[op.0] && plan.reachable_in_step[op.0],
            state,
            PullKind::Step,
            shared,
        )?;
        self.find_published(state, shared);
        let decisions = self.decide(|op| plan.publishes[op.0] || plan.is_root[op.0], shared);
        for (index, decision) in decisions.into_iter().enumerate() {
            let op = OpIndex(index);
            let (Some(key), OpDecision::Runs) = (self.ops[index].status.key(), decision) else {
                continue;
            };
            // An operand whose warm-up failed left this one cold too.
            if let Some(error) = self.failed_operand(op) {
                self.ops[index].status = OpStatus::Failed(error);
                continue;
            }
            let ran = match self.ops[index].job_to_start {
                Some(job_key) => self
                    .start_job(module, StateAccess::Step(&mut *state), op, job_key, shared)
                    .and_then(|()| {
                        self.execute_op(module, StateAccess::Step(&mut *state), op, key, shared)
                    }),
                None => self.execute_op(module, StateAccess::Step(&mut *state), op, key, shared),
            };
            match ran {
                // Without asking whether its key was asked for before: a
                // warmed op's inputs are constants, so its key cannot move.
                // A call's output is its callee's, which the callee kept.
                Ok(Some(outputs)) if plan.publishes[index] => {
                    state.publish(shared.frame, outputs, function.retention_of(op));
                }
                Ok(_) => {}
                // Left cold: the frame that needs it runs it, and reports it.
                Err(error) if plan.reads_files[index] => {
                    self.ops[index].status = OpStatus::Failed(error);
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// A step pulls the output and the sinks; a render, the output alone.
    pub(super) fn run(
        &mut self,
        module: &LoadedModule,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let function = self.function;
        let plan = &function.plan;
        let operations = &function.function.operations;
        let pull = state.pull_kind();
        let reachable = plan.reachable(pull);
        self.compute_keys(module, |op| reachable[op.0], state.read(), pull, shared)?;
        self.ask_the_store(pull, state.read(), shared);
        let wanted = |op: OpIndex| {
            plan.is_root[op.0] && (pull == PullKind::Step || !operations[op.0].is_sink())
        };
        let decisions = self.decide(wanted, shared);
        for (pulled, decision) in self.ops.iter_mut().zip(decisions) {
            pulled.decision = decision;
        }
        let result = (|| {
            for index in 0..self.ops.len() {
                if self.ops[index].decision == OpDecision::Runs {
                    self.run_op(module, state.reborrow(), OpIndex(index), shared)?;
                }
            }
            Ok(())
        })();
        // What a reader that did not run left behind.
        self.transients.clear();
        let cache_hits = self
            .ops
            .iter()
            .filter(|pulled| pulled.outcome() == OpOutcome::CacheHit)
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
        module: &LoadedModule,
        state: StateAccess<'_>,
        op: OpIndex,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let function = self.function;
        let is_placeholder = matches!(self.ops[op.0].status, OpStatus::Placeholder(_));
        // An operand turned out pending as it ran: a call it made waits on a
        // job.
        let operands = &function.plan.operands[op.0];
        let reads_pending = operands
            .iter()
            .any(|operand| matches!(self.ops[operand.0].status, OpStatus::Pending));
        if reads_pending && !is_placeholder {
            self.ops[op.0].status = OpStatus::Pending;
        } else {
            self.run_ready_op(module, state, op, shared)?;
        }
        for operand in operands {
            if function.plan.last_reader[operand.0] == Some(op) {
                self.transients.remove(operand);
            }
        }
        Ok(())
    }

    /// Runs `op`, whose operands are at hand: starts its job, computes its
    /// outputs or makes its placeholder, and publishes what is to be.
    fn run_ready_op(
        &mut self,
        module: &LoadedModule,
        mut state: StateAccess<'_>,
        op: OpIndex,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let operation = &self.function.function.operations[op.0];
        if let Some(job_key) = self.ops[op.0].job_to_start {
            self.start_job(module, state.reborrow(), op, job_key, shared)?;
        }
        let is_placeholder = matches!(self.ops[op.0].status, OpStatus::Placeholder(_));
        let publishable = match &self.ops[op.0].status {
            OpStatus::Current(key) => {
                let key = *key;
                self.execute_op(module, state.reborrow(), op, key, shared)?
            }
            OpStatus::Placeholder(placeholder) => {
                let placeholder = *placeholder;
                self.keep(
                    op,
                    Arc::new(KeyedOutputs {
                        key: placeholder.key(),
                        outputs: placeholder.outputs(),
                        warnings: Vec::new(),
                    }),
                )
            }
            OpStatus::Failed(error) => {
                return Err(error.clone().context(failure_context(operation)));
            }
            OpStatus::Unkeyed | OpStatus::Previous(_) | OpStatus::Pending => None,
        };
        // Published only when asked for before, a placeholder, or a job's: a
        // job's outputs were slow to make, and are what stands in for the op
        // while its next job runs.
        if let Some(outputs) = publishable
            && (self.ops[op.0].asked_before || is_placeholder || operation.is_job())
        {
            state
                .read()
                .publish(shared.frame, outputs, self.function.retention_of(op));
        }
        Ok(())
    }

    /// The key and the status of every op `include` accepts, in index order:
    /// an operand's are there before its consumer's.
    fn compute_keys(
        &mut self,
        module: &LoadedModule,
        include: impl Fn(OpIndex) -> bool,
        state: &SimulationState,
        pull: PullKind,
        shared: &SharedContext<'_>,
    ) -> Result<()> {
        let function = self.function;
        for (index, operation) in function.function.operations.iter().enumerate() {
            let op = OpIndex(index);
            if include(op) {
                self.key_op(module, op, operation, state, pull, shared)
                    .with_context(|| {
                        format!("Keying operation \"{}\"", operation.display_label())
                    })?;
            }
        }
        Ok(())
    }

    /// Decides `op`'s status and key: what stands in for it when an input is
    /// pending; its job's status when it is a job; and, in `Live`, what the
    /// functions it calls stand in with, which its key then says.
    fn key_op(
        &mut self,
        module: &LoadedModule,
        op: OpIndex,
        operation: &'a Operation,
        state: &SimulationState,
        pull: PullKind,
        shared: &SharedContext<'_>,
    ) -> Result<()> {
        if let Some(status) = self.status_from_operands(op, state, shared) {
            self.ops[op.0].status = status;
            return Ok(());
        }
        let (key, calls) = {
            let ctx = self.key_context(state, pull, shared);
            let key = op_key(op, operation, &ctx)?;
            let key = with_callee_leaves(op, key, &self.function.plan.callee_leaves[op.0], &ctx)?;
            let calls = match shared.jobs.mode {
                // Nothing stands in for anything: a call is current, or
                // pending, which the op learns as it makes it.
                ModeKind::Await => PredictedCalls::Known(Vec::new()),
                ModeKind::Live => operation.predicted_calls(op, &ctx)?,
            };
            (key, calls)
        };
        let predicted = match calls {
            PredictedCalls::Known(calls) => {
                Some(self.predict_calls(module, op, &calls, state, pull, shared)?)
            }
            PredictedCalls::Unknown => None,
        };
        let (mut key, calls_volatile) = self.fold_predicted_calls(op, key, predicted.as_deref());
        let volatile = calls_volatile
            || self.function.plan.operands[op.0]
                .iter()
                .any(|operand| self.ops[operand.0].volatile);
        if volatile {
            self.ops[op.0].volatile = true;
            key = volatile_key(key);
        }
        let status = match (operation.runs_as(), volatile) {
            (RunsAs::Job(_), false) => self.job_status(op, key, state, shared),
            // Keyed anew every pull, its job would never be found done.
            (RunsAs::Job(_), true) => {
                return Err(unsupported_error!(
                    "a file read or a decode whose input comes from a call the live preview cannot plan ahead"
                )
                .fix("feed the switcher's selector or the state read's steps from a variable rather than from another node"));
            }
            (RunsAs::Inline(_), _) => OpStatus::Current(key),
        };
        self.ops[op.0].status = status;
        Ok(())
    }

    /// `op`'s status when an operand failed - failed too - or is pending -
    /// what stands in for it. `None` when every operand is at hand.
    fn status_from_operands(
        &mut self,
        op: OpIndex,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> Option<OpStatus> {
        if let Some(error) = self.failed_operand(op) {
            return Some(OpStatus::Failed(error));
        }
        self.function.plan.operands[op.0]
            .iter()
            .any(|operand| matches!(self.ops[operand.0].status, OpStatus::Pending))
            .then(|| self.stand_in(op, state, shared))
    }

    /// The error of `op`'s first operand that failed.
    fn failed_operand(&self, op: OpIndex) -> Option<Error> {
        self.function.plan.operands[op.0]
            .iter()
            .find_map(|operand| match &self.ops[operand.0].status {
                OpStatus::Failed(error) => Some(error.clone()),
                OpStatus::Unkeyed
                | OpStatus::Current(_)
                | OpStatus::Previous(_)
                | OpStatus::Placeholder(_)
                | OpStatus::Pending => None,
            })
    }

    /// `op`'s `key` folded with what the calls it makes stand in with, as
    /// `predicted` - `None` when the key pass cannot tell which calls - and
    /// whether those calls make it volatile.
    fn fold_predicted_calls(
        &mut self,
        op: OpIndex,
        key: Key,
        predicted: Option<&[PredictedOutput]>,
    ) -> (Key, bool) {
        let Some(predicted) = predicted else {
            return (key, self.function.plan.calls_job_functions[op.0]);
        };
        self.ops[op.0].calls_start_jobs = predicted.iter().any(|output| output.starts_jobs);
        if predicted.iter().any(|output| output.volatile) {
            return (key, true);
        }
        if !predicted.iter().any(|output| output.loading) {
            return (key, false);
        }
        self.loading = true;
        // Keyed by what stands in for the jobs its callees wait on, which
        // their outputs' keys say.
        let output_keys: Vec<Option<Key>> = predicted.iter().map(|output| output.key).collect();
        (Key::of(&(key, output_keys)), false)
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
            JobStatus::Running => self.stand_in(op, state, shared),
            JobStatus::NotStarted => {
                self.ops[op.0].job_to_start = Some(key);
                if shared.jobs.runs_jobs_at_once() {
                    OpStatus::Current(key)
                } else {
                    self.stand_in(op, state, shared)
                }
            }
        }
    }

    /// What stands in for `op`'s outputs while it is pending, and its key:
    /// in `Live`, its own outputs from before, else its placeholder. Pending
    /// otherwise. Marks the pull, and its jobs, loading when something
    /// stands in.
    fn stand_in(
        &mut self,
        op: OpIndex,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> OpStatus {
        if shared.jobs.mode == ModeKind::Await {
            return OpStatus::Pending;
        }
        self.loading = true;
        shared.jobs.mark_loading();
        if let Some(previous) = &self.memory.root_outputs[op.0] {
            return OpStatus::Previous(previous.key);
        }
        if let Some(key) = self.memory.last_keys[op.0]
            && let Some(found) = state.find_in(shared.store, key)
        {
            self.ops[op.0].found = Some(found);
            return OpStatus::Previous(key);
        }
        match self.function.function.operations[op.0].placeholder_while_pending() {
            Some(placeholder) => OpStatus::Placeholder(placeholder),
            None => OpStatus::Pending,
        }
    }

    /// Notes `key` as the one `op` last had an output of its own under:
    /// written only when it moved, so a render or a prediction reading the
    /// step's memory copies it only then.
    fn remember_key(&mut self, op: OpIndex, key: Key) {
        if self.memory.last_keys[op.0] != Some(key) {
            self.memory.to_mut().last_keys[op.0] = Some(key);
        }
    }

    /// The outputs of `calls`, which `op` makes, as their keys say they
    /// will be: each callee's keys computed, nothing run.
    fn predict_calls(
        &self,
        module: &LoadedModule,
        op: OpIndex,
        calls: &[PredictedCall],
        state: &SimulationState,
        pull: PullKind,
        shared: &SharedContext<'_>,
    ) -> Result<Vec<PredictedOutput>> {
        let mut predicted: Vec<PredictedOutput> = Vec::with_capacity(calls.len());
        for call in calls {
            let argument_keys = call
                .arguments
                .iter()
                .map(|argument| match argument {
                    PredictedArgument::Key(key) => Some(*key),
                    PredictedArgument::OutputOf(earlier) => predicted.get(*earlier)?.key,
                })
                .collect::<Option<Vec<Key>>>();
            // An argument pending: so is the call, which the op learns as it
            // makes it.
            let Some(argument_keys) = argument_keys else {
                predicted.push(PredictedOutput::PENDING);
                continue;
            };
            let (function, path) = self.path.call_at(&self.function.function, op, call.slot)?;
            predicted.push(module.predict_call(
                state,
                function,
                path,
                &argument_keys,
                pull,
                shared,
            )?);
        }
        Ok(predicted)
    }

    /// Computes the keys a pull of the call would, and what its output
    /// would be keyed by: what an op calling it keys itself by, before
    /// making the call.
    pub(super) fn predict_output(
        mut self,
        module: &LoadedModule,
        state: &SimulationState,
        pull: PullKind,
        shared: &SharedContext<'_>,
    ) -> Result<PredictedOutput> {
        let reachable = self.function.plan.reachable(pull);
        self.compute_keys(module, |op| reachable[op.0], state, pull, shared)?;
        let output = self
            .function
            .function
            .output_pin()
            .internal_context("a called function has no output")?;
        // An op of the call, or a function one calls, starts a job.
        let starts_jobs = self
            .ops
            .iter()
            .any(|pulled| pulled.job_to_start.is_some() || pulled.calls_start_jobs);
        let (key, loading, volatile) = match output {
            OutputPinRef::Operation { op, output } => (
                self.ops[op.0].status.key().map(|key| key.of_output(output)),
                self.loading,
                self.ops[op.0].volatile,
            ),
            OutputPinRef::Source(_) => (Some(self.inputs(shared).input_key(output)?), false, false),
        };
        Ok(PredictedOutput {
            key,
            loading,
            volatile,
            starts_jobs,
        })
    }

    /// Asks the store for every key whose output may be kept: notes which
    /// were asked for before, keeps what it holds in the working set, and
    /// adopts or publishes each root's. A render only looks, and publishes
    /// no op output: what it asks for is its step's, or an export's that
    /// nobody asks for again.
    fn ask_the_store(
        &mut self,
        pull: PullKind,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) {
        let plan = &self.function.plan;
        for index in 0..self.ops.len() {
            let op = OpIndex(index);
            let (Some(key), true) = (self.ops[index].status.key(), self.publishes(op)) else {
                continue;
            };
            // What this simulation uses stays in the store, read this pull
            // or not: an op upstream of a hit is never asked for.
            let (published, asked_before) = match pull {
                PullKind::Step => {
                    let (published, asked) = state.find_and_record_ask_in(shared.store, key);
                    (published, asked == KeyAsked::Again)
                }
                PullKind::Render => (state.find_in(shared.store, key), false),
            };
            self.ops[index].asked_before = asked_before;
            if let Some(published) = &published {
                self.ops[index].found = Some(published.clone());
                if matches!(self.ops[index].status, OpStatus::Current(_)) {
                    self.remember_key(op, key);
                }
            }
            if plan.is_root[index] {
                match published {
                    Some(published) => self.adopt_published_root(op, published),
                    None if asked_before => self.publish_own_root(op, key, state, shared),
                    None => {}
                }
            }
        }
    }

    /// What another simulation already published of each op that may be
    /// kept, found: a warm-up does not run it again.
    fn find_published(&mut self, state: &SimulationState, shared: &SharedContext<'_>) {
        for index in 0..self.ops.len() {
            if let (Some(key), true) =
                (self.ops[index].status.key(), self.publishes(OpIndex(index)))
                && let Some(found) = state.find_in(shared.store, key)
            {
                self.ops[index].found = Some(found);
            }
        }
    }

    /// Takes what another simulation, or this call before a recompile,
    /// published under the root's key.
    fn adopt_published_root(&mut self, root: OpIndex, published: Arc<KeyedOutputs>) {
        if self.memory.root_outputs[root.0]
            .as_ref()
            .is_none_or(|outputs| outputs.key != published.key)
        {
            self.memory.to_mut().root_outputs[root.0] = Some(published);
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

    /// Which ops run: a `wanted` op whose output is not at hand - or that
    /// failed, to report it - an op starting a job, its own or a callee's,
    /// then each operand of something that runs and reads them whose output
    /// is not at hand either. A consumer comes after its operands, so one
    /// walk back from the end decides it; an output at hand cuts its whole
    /// upstream, and so does what stands in for a pending op.
    /// Which ops are needed though at hand comes with it.
    fn decide(
        &self,
        wanted: impl Fn(OpIndex) -> bool,
        shared: &SharedContext<'_>,
    ) -> Vec<OpDecision> {
        let mut decisions = vec![OpDecision::NotNeeded; self.ops.len()];
        let need = |decision: &mut OpDecision| {
            if *decision == OpDecision::NotNeeded {
                *decision = OpDecision::Needed;
            }
        };
        for index in (0..self.ops.len()).rev() {
            let op = OpIndex(index);
            let pulled = &self.ops[index];
            if pulled.job_to_start.is_some() || pulled.calls_start_jobs {
                decisions[index] = OpDecision::Runs;
            }
            let is_missing = match &pulled.status {
                OpStatus::Failed(_) => true,
                OpStatus::Unkeyed | OpStatus::Pending => false,
                OpStatus::Current(_) | OpStatus::Previous(_) | OpStatus::Placeholder(_) => {
                    !self.has_output(op)
                }
            };
            if wanted(op) {
                if is_missing {
                    decisions[index] = OpDecision::Runs;
                } else {
                    need(&mut decisions[index]);
                }
            }
            if decisions[index] != OpDecision::Runs || !self.reads_operands(op, shared) {
                continue;
            }
            for &operand in &self.function.plan.operands[index] {
                if self.ops[operand.0].status.key().is_some() && !self.has_output(operand) {
                    decisions[operand.0] = OpDecision::Runs;
                } else {
                    need(&mut decisions[operand.0]);
                }
            }
        }
        decisions
    }

    /// What became of each op of this pull, for a profiled pull: once
    /// [`Self::run`] ran.
    pub(super) fn samples(&self) -> impl Iterator<Item = OpSample> + '_ {
        let path_placed_by = self.path.outermost_placed_by();
        self.ops
            .iter()
            .zip(&self.function.function.operations)
            .enumerate()
            .map(move |(index, (pulled, operation))| OpSample {
                id: self.op_call_id(OpIndex(index)),
                kind: OperationKind::from(operation),
                outcome: pulled.outcome(),
                placed_by: path_placed_by.or(match operation {
                    Operation::Call(OpCall { placed_by, .. }) => *placed_by,
                    _ => None,
                }),
                self_cpu_time: pulled.self_cpu_time,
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
                !(self.function.function.operations[op.0].is_job()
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
    /// lookup an op reading it makes, `OpInputs`).
    fn has_output(&self, op: OpIndex) -> bool {
        matches!(self.ops[op.0].status, OpStatus::Previous(_))
            || self.transients.contains_key(&op)
            || kept_outputs(op, &self.ops, &self.memory.root_outputs).is_some()
    }

    /// Whether `op`'s output may be kept in the store: the plan's say, or a
    /// placeholder, which any pull may show - but never a volatile one.
    fn publishes(&self, op: OpIndex) -> bool {
        let pulled = &self.ops[op.0];
        (self.function.plan.publishes[op.0] || matches!(pulled.status, OpStatus::Placeholder(_)))
            && !pulled.volatile
    }

    fn inputs<'b>(&'b self, shared: &SharedContext<'b>) -> OpInputs<'b> {
        OpInputs {
            transients: &self.transients,
            root_outputs: &self.memory.root_outputs,
            ops: &self.ops,
            sources: &self.function.function.sources,
            constant_keys: &self.function.constant_keys,
            arguments: self.arguments,
            variables: shared.variables,
            render_size: shared.render_size,
        }
    }

    fn key_context<'b>(
        &'b self,
        state: &'b SimulationState,
        pull: PullKind,
        shared: &'b SharedContext<'_>,
    ) -> KeyContext<'b> {
        KeyContext {
            inputs: self.inputs(shared),
            function: &self.function.function,
            config_keys: &self.function.config_keys,
            input_pins: &self.function.plan.input_pins,
            state,
            pull,
            path: self.path.clone(),
            audio_capture: shared.audio_capture,
            files_root: shared.files_root,
        }
    }

    /// Runs `op`, whose status is current, and keeps its outputs under
    /// `key`, with what degrades them: its own warnings, its calls' and its
    /// operands'. Returns them when they are to be published. An op calling
    /// a function that turns out pending is pending too, and keeps nothing.
    fn execute_op(
        &mut self,
        module: &LoadedModule,
        mut state: StateAccess<'_>,
        op: OpIndex,
        key: Key,
        shared: &mut SharedContext<'_>,
    ) -> Result<Option<Arc<KeyedOutputs>>> {
        let function = self.function;
        let operation = &function.function.operations[op.0];
        let _scope =
            tracing::info_span!("execute", kind = <&'static str>::from(operation)).entered();
        // What it counts and its passes' GPU time are its own; a function it
        // calls enters its own ops.
        let running_before = shared.frame.enter_op(RunningOp {
            kind: OperationKind::from(operation),
            // Only a timed pass reads it: not worth a call path's clone
            // otherwise.
            id: shared.frame.is_timing().then(|| self.op_call_id(op)),
        });
        let timing = shared
            .op_samples
            .as_deref_mut()
            .map(|samples| (samples.start_op(), Instant::now()));
        let ran = self.execute_inline_or_job(module, state.reborrow(), op, key, shared);
        let self_cpu_time = match (timing, shared.op_samples.as_deref_mut()) {
            (Some((calls_before, started)), Some(samples)) => {
                samples.finish_op(calls_before, started.elapsed())
            }
            _ => Duration::ZERO,
        };
        shared.frame.leave_op(running_before);
        let Some((outputs, mut warnings)) = ran? else {
            return Ok(None);
        };
        {
            let inputs = self.inputs(shared);
            for &operand in &function.plan.operands[op.0] {
                warnings.extend(inputs.operation_warnings(operand)?);
            }
        }
        lock(&state.read().executed).push((self.path.clone(), op));
        shared.store.counters().add(Counter::OpsExecuted, 1);
        self.ops[op.0].executed = true;
        self.ops[op.0].self_cpu_time = self_cpu_time;
        self.remember_key(op, key);
        Ok(self.keep(
            op,
            Arc::new(KeyedOutputs {
                key,
                outputs,
                warnings: deduplicated(warnings),
            }),
        ))
    }

    /// Runs `op`'s `execute`, or takes its job's result: its outputs and
    /// warnings, or `None` when a function it calls is pending, which makes
    /// it pending too.
    fn execute_inline_or_job(
        &mut self,
        module: &LoadedModule,
        mut state: StateAccess<'_>,
        op: OpIndex,
        key: Key,
        shared: &mut SharedContext<'_>,
    ) -> Result<Option<(Vec<Data>, Vec<Error>)>> {
        let operation = &self.function.function.operations[op.0];
        let label = || failure_context(operation);
        match operation.runs_as() {
            RunsAs::Inline(inline) => {
                let (output, warnings) =
                    self.run_in_context(module, state.reborrow(), op, key, shared, |ctx| {
                        inline.execute(ctx).with_context(label)
                    })?;
                match output {
                    OpOutput::Ready(outputs) => Ok(Some((outputs, warnings))),
                    OpOutput::Pending => {
                        self.ops[op.0].status = OpStatus::Pending;
                        Ok(None)
                    }
                }
            }
            // Started before, by this run when it is under an inline spawner.
            RunsAs::Job(_) => match shared.jobs.status(key) {
                JobStatus::Done(outputs) => Ok(Some((outputs.to_vec(), Vec::new()))),
                JobStatus::Failed(error) => Err(error.context(label())),
                JobStatus::Running | JobStatus::NotStarted => Err(internal_error!(
                    "operation {op:?} ran before its job was done"
                )),
            },
        }
    }

    /// Runs `op` for its job, keyed `key`, and starts it.
    fn start_job(
        &mut self,
        module: &LoadedModule,
        state: StateAccess<'_>,
        op: OpIndex,
        key: Key,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let operation = &self.function.function.operations[op.0];
        let RunsAs::Job(job_op) = operation.runs_as() else {
            return Err(internal_error!(
                "operation {op:?} starts a job but is not one"
            ));
        };
        let (job, _) = self.run_in_context(module, state, op, key, shared, |ctx| {
            job_op.job(ctx).with_context(|| failure_context(operation))
        })?;
        shared.jobs.start(key, OperationKind::from(operation), job);
        Ok(())
    }

    /// What `run` makes of `op`'s context, keyed `key`, and the warnings it
    /// gave.
    fn run_in_context<T>(
        &mut self,
        module: &LoadedModule,
        state: StateAccess<'_>,
        op: OpIndex,
        key: Key,
        shared: &mut SharedContext<'_>,
        run: impl FnOnce(&mut GpuContext) -> Result<T>,
    ) -> Result<(T, Vec<Error>)> {
        let handed_over = self.hand_over_operands(op);
        let inputs = self.inputs(shared);
        let scope = CallScope {
            module,
            function: &self.function.function,
            state,
            path: self.path.clone(),
            op,
        };
        let mut ctx = GpuContext::new(shared.reborrow(), scope, inputs, handed_over, key);
        let made = run(&mut ctx)?;
        Ok((made, ctx.take_warnings()))
    }

    /// Keeps `op`'s outputs for the rest of the pull: as the call's root, or
    /// as a transient until its last reader. Returns them when they are to
    /// be published.
    fn keep(&mut self, op: OpIndex, outputs: Arc<KeyedOutputs>) -> Option<Arc<KeyedOutputs>> {
        let publishes = self.publishes(op);
        if self.function.plan.is_root[op.0] {
            self.memory.to_mut().root_outputs[op.0] = Some(outputs.clone());
            return publishes.then_some(outputs);
        }
        if publishes {
            // Read from here this pull even when it is published: the store
            // may not take it.
            self.transients
                .insert(op, TransientOutputs::Shared(outputs.clone()));
            return Some(outputs);
        }
        // Moved, not cloned, when held here alone: an output handed over to
        // its reader is then held by the transients alone.
        self.transients
            .insert(op, TransientOutputs::from(Arc::unwrap_or_clone(outputs)));
        None
    }

    /// The operands' outputs the plan hands over to `reader`, out of the
    /// transients: each is read by one of its pins alone, and by no op after
    /// it.
    fn hand_over_operands(&mut self, reader: OpIndex) -> Vec<((OpIndex, usize), Option<Data>)> {
        self.function.plan.handed_over_to[reader.0]
            .iter()
            .filter_map(|&(op, output)| {
                let data = self.transients.get_mut(&op)?.hand_over(output)?;
                Some(((op, output), data))
            })
            .collect()
    }

    /// The call's output, with its key and what degrades it: an op's, or a
    /// source's - an argument passed through, a constant. An output op that
    /// is pending shows, in `Live`, its previous output when it has one.
    pub(super) fn output(&self, shared: &SharedContext<'_>) -> Result<Pulled> {
        let Some(output) = self.function.function.output_pin() else {
            return Ok(Pulled::Ready(None));
        };
        Ok(match output {
            OutputPinRef::Operation { op, output } => {
                let outputs = match (&self.ops[op.0].status, &self.memory.root_outputs[op.0]) {
                    (OpStatus::Pending, Some(previous)) if shared.jobs.mode == ModeKind::Live => {
                        shared.jobs.mark_loading();
                        previous
                    }
                    (OpStatus::Pending, _) => return Ok(Pulled::Pending),
                    (_, Some(outputs)) => outputs,
                    (_, None) => {
                        return Err(internal_error!("the call's output op kept no output"));
                    }
                };
                let data = outputs.output(op, output)?.clone();
                Pulled::Ready(Some(PulledOutput {
                    data: KeyedData {
                        key: outputs.key.of_output(output),
                        data,
                    },
                    warnings: outputs.warnings.clone(),
                }))
            }
            OutputPinRef::Source(_) => Pulled::Ready(Some(PulledOutput {
                data: self.inputs(shared).resolve_keyed(output)?,
                warnings: Vec::new(),
            })),
        })
    }
}

/// What an error of `operation` says it was doing.
fn failure_context(operation: &Operation) -> String {
    format!("Operation \"{}\" failed", operation.display_label())
}

/// `key`, made unique: what a volatile op is keyed by, so that nothing it
/// makes - an image identified by its op's key - is taken for what another
/// pull made.
fn volatile_key(key: Key) -> Key {
    Key::of(&(key, Key::unique()))
}

/// The ops instantiation may run: warmable kinds whose inputs are all
/// constants or other such ops, and which call nothing, or functions that can
/// run at load when the warm-up `makes_calls`. In index order, so an op's
/// inputs are classified before it.
pub(super) fn warmable_ops(
    function: &Function,
    calls_at_load: &[CallsAtLoad],
    makes_calls: bool,
) -> Vec<bool> {
    let mut warmable = vec![false; function.operations.len()];
    for (index, operation) in function.operations.iter().enumerate() {
        let calls_run = match calls_at_load[index] {
            CallsAtLoad::NoCall => true,
            CallsAtLoad::CanRun => makes_calls,
            CallsAtLoad::NeedAFrame => false,
        };
        warmable[index] = operation.is_warmable()
            && calls_run
            && operation.inputs().iter().all(|from| match from {
                OutputPinRef::Operation { op, .. } => warmable[op.0],
                OutputPinRef::Source(source) => {
                    matches!(function.sources[source.0], Source::Constant(_))
                }
            });
    }
    warmable
}

/// `warnings`, each once: two operands degraded by the same upstream cause
/// both carry it, and without this a chain of diamonds would double it at
/// each one.
fn deduplicated(warnings: Vec<Error>) -> Vec<Error> {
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
