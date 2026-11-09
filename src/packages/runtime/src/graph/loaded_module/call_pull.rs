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
use crate::gpu::cache_store::KeyAsked;
use crate::graph::key_pass::{
    KeyContext, PredictedArgument, PredictedCall, PredictedCalls, op_key, predicted_calls,
    with_callee_leaves,
};
use crate::jobs::{EvaluationMode, JobStatus, Placeholder};
use crate::prelude::*;
use std::collections::HashSet;
use utils::lock;

/// One pull of one call: its keys and its transients, which live only as
/// long as the pull. Every op's key and status is decided before the first
/// op runs - what a job not done, or a call to a function waiting on one,
/// leaves in its place included - so the store is asked once, and the ops
/// run once, in index order (`228-Async Ops as Jobs.md`).
pub(super) struct CallPull<'a> {
    function: &'a LoadedFunction,
    path: CallPath,
    argument_keys: &'a [Key],
    /// Empty while the pull only plans a call, which computes keys alone.
    arguments: &'a [Data],
    /// The call's memory: taken from the simulation by a step, which puts
    /// it back after; a copy a render drops.
    memory: CallMemory,
    /// This pull's outputs that are not kept past it, held until their last
    /// reader ran. One the plan hands over leaves when that last reader
    /// starts.
    transients: HashMap<OpIndex, TransientOutputs>,
    /// What each op's readers key themselves on this pull: its own key, or
    /// that of what stands in for it. `None` for an op that is unreachable,
    /// pending, or that the warm-up left cold.
    keys: Vec<Option<Key>>,
    statuses: Vec<OpStatus>,
    /// The job an op starts this pull, its own, with its key: one not
    /// started yet, or due to be retried.
    jobs_to_start: Vec<Option<JobToStart<'a>>>,
    /// A function the op calls starts a job this pull: the op runs, to
    /// make the call, even when its output is at hand.
    calls_start_jobs: Vec<bool>,
    /// The op's key says less than what it computes from: it calls
    /// functions running jobs, and which ones depends on what runs before
    /// it. Never found, never published: it runs every pull, and so does
    /// what reads it.
    volatile: Vec<bool>,
    /// Whether each op's key was asked for in an earlier step: what its
    /// output is published on (`CacheStore::get_and_record_ask`).
    asked_before: Vec<bool>,
    /// Something this pull computes from stands in for a pending op.
    loading: bool,
}

/// A job op's job to start, under the op's own key.
#[derive(Clone, Copy)]
struct JobToStart<'a> {
    key: Key,
    job_op: &'a dyn ExecuteJob,
}

/// What an op's outputs are this pull. Pending is a status the pull keeps,
/// never something an op sees: an op with a pending input does not run.
#[derive(Debug, Clone)]
enum OpStatus {
    /// Its own, under its key.
    Current,
    /// Its job, or an input's, is not done: its own outputs from before,
    /// under the key they were made with - its previous root output, or
    /// the store's.
    Previous,
    /// Its job, or an input's, is not done, and it has no outputs from
    /// before: its placeholder, under the placeholder's key.
    Placeholder(Placeholder),
    /// Its job, an input's or a call's is not done, and nothing stands in
    /// for it: no key, never run.
    Pending,
    /// Its job failed: the pull fails with that error if it needs the op.
    Failed(Error),
}

impl<'a> CallPull<'a> {
    pub(super) fn new(
        function: &'a LoadedFunction,
        path: CallPath,
        argument_keys: &'a [Key],
        arguments: &'a [Data],
        memory: CallMemory,
    ) -> Self {
        let op_count = function.function.operations.len();
        Self {
            function,
            path,
            argument_keys,
            arguments,
            memory,
            transients: HashMap::new(),
            keys: vec![None; op_count],
            statuses: vec![OpStatus::Current; op_count],
            jobs_to_start: vec![None; op_count],
            calls_start_jobs: vec![false; op_count],
            volatile: vec![false; op_count],
            asked_before: vec![false; op_count],
            loading: false,
        }
    }

    /// The call's memory, for a step to put back in the simulation.
    pub(super) fn into_memory(self) -> CallMemory {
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
        let ops_to_run = self.ops_to_run(|op| plan.publishes[op.0] || plan.is_root[op.0], shared);
        for (index, &runs) in ops_to_run.iter().enumerate() {
            let (Some(key), true) = (self.keys[index], runs) else {
                continue;
            };
            // An operand whose warm-up failed was left cold: so is this.
            if plan.operands[index]
                .iter()
                .any(|operand| self.keys[operand.0].is_none())
            {
                self.keys[index] = None;
                continue;
            }
            let state = StateAccess::Step(&mut *state);
            match self.execute_op(module, state, OpIndex(index), key, shared) {
                // Without asking whether its key was asked for before: a
                // warmed op's inputs are constants, so its key cannot move.
                // A call's output is its callee's, which the callee kept.
                Ok(Some(outputs)) if plan.publishes[index] => {
                    shared.frame.publish_on_submit(outputs);
                }
                Ok(_) => {}
                // Left cold: the frame that needs it runs it, and reports it.
                Err(_) if plan.reads_files[index] => self.keys[index] = None,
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
        let ops_to_run = self.ops_to_run(wanted, shared);
        let result = (|| {
            for (index, &runs) in ops_to_run.iter().enumerate() {
                if runs {
                    self.run_op(module, state.reborrow(), OpIndex(index), shared)?;
                }
            }
            Ok(())
        })();
        // What a reader that did not run left behind.
        self.transients.clear();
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
        let is_placeholder = matches!(self.statuses[op.0], OpStatus::Placeholder(_));
        // An operand turned out pending as it ran: a call it made waits on a
        // job.
        let operands = &function.plan.operands[op.0];
        let reads_pending = operands
            .iter()
            .any(|operand| matches!(self.statuses[operand.0], OpStatus::Pending));
        if reads_pending && !is_placeholder {
            self.statuses[op.0] = OpStatus::Pending;
            self.keys[op.0] = None;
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
        if let Some(job) = self.jobs_to_start[op.0] {
            self.start_job(module, state.reborrow(), op, job, shared)?;
        }
        let is_placeholder = matches!(self.statuses[op.0], OpStatus::Placeholder(_));
        let publishable = match (self.statuses[op.0].clone(), self.keys[op.0]) {
            (OpStatus::Current, Some(key)) => {
                self.execute_op(module, state.reborrow(), op, key, shared)?
            }
            (OpStatus::Placeholder(placeholder), Some(key)) => self.keep(
                op,
                Arc::new(KeyedOutputs {
                    key,
                    outputs: placeholder.outputs(),
                    warnings: Vec::new(),
                }),
            ),
            (OpStatus::Failed(error), _) => return Err(error.context(failure_context(operation))),
            (OpStatus::Current | OpStatus::Placeholder(_), None)
            | (OpStatus::Previous | OpStatus::Pending, _) => None,
        };
        // Published only when asked for before, a placeholder, or a job's: a
        // job's outputs were slow to make, and are what stands in for the op
        // while its next job runs.
        if let Some(outputs) = publishable
            && (self.asked_before[op.0] || is_placeholder || operation.is_job())
        {
            state.read().keep_in_working_set(outputs.clone());
            shared.frame.publish_on_submit(outputs);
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
        operation: &Operation,
        state: &SimulationState,
        pull: PullKind,
        shared: &SharedContext<'_>,
    ) -> Result<()> {
        if let Some((status, key)) = self.status_from_operands(op, state, shared) {
            self.statuses[op.0] = status;
            self.keys[op.0] = key;
            return Ok(());
        }
        let (key, calls) = {
            let ctx = self.key_context(state, pull, shared);
            let key = op_key(op, operation, &ctx)?;
            let key = with_callee_leaves(op, key, &self.function.plan.callee_leaves[op.0], &ctx)?;
            let calls = match shared.jobs.mode {
                // Nothing stands in for anything: a call is current, or
                // pending, which the op learns as it makes it.
                EvaluationMode::Await => PredictedCalls::Known(Vec::new()),
                EvaluationMode::Live => predicted_calls(op, operation, &ctx)?,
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
                .any(|operand| self.volatile[operand.0]);
        if volatile {
            self.volatile[op.0] = true;
            key = volatile_key(key);
        }
        let function = self.function;
        let (status, key) = match (function.function.operations[op.0].runs_as(), volatile) {
            (RunsAs::Job(job_op), false) => self.job_status(op, job_op, key, state, shared),
            // Keyed anew every pull, its job would never be found done.
            (RunsAs::Job(_), true) => {
                return Err(unsupported_error!(
                    "a file read or a decode whose input comes from a call the live preview cannot plan ahead"
                )
                .fix("feed the switcher's selector or the state read's steps from a variable rather than from another node"));
            }
            (RunsAs::Inline(_), _) => (OpStatus::Current, Some(key)),
        };
        self.statuses[op.0] = status;
        self.keys[op.0] = key;
        Ok(())
    }

    /// `op`'s status and key when an operand failed - failed too - or is
    /// pending - what stands in for it. `None` when every operand is at hand.
    fn status_from_operands(
        &mut self,
        op: OpIndex,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> Option<(OpStatus, Option<Key>)> {
        let function = self.function;
        let operands = &function.plan.operands[op.0];
        if let Some(error) = operands
            .iter()
            .find_map(|operand| match &self.statuses[operand.0] {
                OpStatus::Failed(error) => Some(error.clone()),
                OpStatus::Current
                | OpStatus::Previous
                | OpStatus::Placeholder(_)
                | OpStatus::Pending => None,
            })
        {
            return Some((OpStatus::Failed(error), None));
        }
        operands
            .iter()
            .any(|operand| matches!(self.statuses[operand.0], OpStatus::Pending))
            .then(|| self.stand_in(op, state, shared))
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
        self.calls_start_jobs[op.0] = predicted.iter().any(|output| output.starts_jobs);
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
    /// output is in the store or its job is done - or will be at once,
    /// under an inline spawner - and otherwise what stands in for it, its
    /// job started by the run when it is not under way.
    fn job_status(
        &mut self,
        op: OpIndex,
        job_op: &'a dyn ExecuteJob,
        key: Key,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> (OpStatus, Option<Key>) {
        // Another simulation's, or this one's from before a recompile: no
        // job needed.
        if let Some(found) = shared.store.get(key) {
            state.keep_in_working_set(found);
            self.memory.last_keys[op.0] = Some(key);
            return (OpStatus::Current, Some(key));
        }
        match shared.jobs.status(key) {
            JobStatus::Done(_) => (OpStatus::Current, Some(key)),
            JobStatus::Failed(error) => (OpStatus::Failed(error), Some(key)),
            JobStatus::Running => self.stand_in(op, state, shared),
            JobStatus::NotStarted if shared.jobs.runs_jobs_at_once() => {
                (OpStatus::Current, Some(key))
            }
            JobStatus::NotStarted => {
                self.jobs_to_start[op.0] = Some(JobToStart { key, job_op });
                self.stand_in(op, state, shared)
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
    ) -> (OpStatus, Option<Key>) {
        if shared.jobs.mode == EvaluationMode::Await {
            return (OpStatus::Pending, None);
        }
        self.loading = true;
        shared.jobs.mark_loading();
        if let Some(previous) = &self.memory.root_outputs[op.0] {
            return (OpStatus::Previous, Some(previous.key));
        }
        if let Some(key) = self.memory.last_keys[op.0]
            && let Some(found) = shared.store.get(key)
        {
            state.keep_in_working_set(found);
            return (OpStatus::Previous, Some(key));
        }
        match self.function.function.operations[op.0].placeholder_while_pending() {
            Some(placeholder) => (OpStatus::Placeholder(placeholder), Some(placeholder.key())),
            None => (OpStatus::Pending, None),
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
        Ok(match output {
            OutputPinRef::Operation { op, output } => PredictedOutput {
                key: self.keys[op.0].map(|key| key.of_output(output)),
                loading: self.loading,
                volatile: self.volatile[op.0],
                starts_jobs: starts_jobs(&self.jobs_to_start, &self.calls_start_jobs),
            },
            OutputPinRef::Source(_) => PredictedOutput {
                key: Some(self.inputs(shared.store).input_key(
                    output,
                    shared.variables,
                    shared.render_size,
                )?),
                loading: false,
                volatile: false,
                starts_jobs: starts_jobs(&self.jobs_to_start, &self.calls_start_jobs),
            },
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
        for index in 0..self.keys.len() {
            let op = OpIndex(index);
            let (Some(key), true) = (self.keys[index], self.publishes(op)) else {
                continue;
            };
            let (published, asked_before) = match pull {
                PullKind::Step => {
                    let (published, asked) = shared.store.get_and_record_ask(key);
                    (published, asked == KeyAsked::Again)
                }
                PullKind::Render => (shared.store.get(key), false),
            };
            self.asked_before[index] = asked_before;
            // What this simulation uses stays in the store, read this pull
            // or not: an op upstream of a hit is never asked for.
            if let Some(published) = &published {
                state.keep_in_working_set(published.clone());
                if matches!(self.statuses[index], OpStatus::Current) {
                    self.memory.last_keys[index] = Some(key);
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

    /// Takes what another simulation, or this call before a recompile,
    /// published under the root's key.
    fn adopt_published_root(&mut self, root: OpIndex, published: Arc<KeyedOutputs>) {
        let own = &mut self.memory.root_outputs[root.0];
        if own
            .as_ref()
            .is_none_or(|outputs| outputs.key != published.key)
        {
            *own = Some(published);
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
            state.keep_in_working_set(own.clone());
            shared.frame.publish_on_submit(own.clone());
        }
    }

    /// Which ops run: a `wanted` op whose output is not at hand - or that
    /// failed, to report it - an op starting a job, its own or a callee's,
    /// then each operand of something that runs and reads them whose output
    /// is not at hand either. A consumer comes after its operands, so one
    /// walk back from the end decides it; an output at hand cuts its whole
    /// upstream, and so does what stands in for a pending op.
    fn ops_to_run(
        &self,
        wanted: impl Fn(OpIndex) -> bool,
        shared: &SharedContext<'_>,
    ) -> Vec<bool> {
        let operations = &self.function.function.operations;
        let mut runs = vec![false; operations.len()];
        for index in (0..operations.len()).rev() {
            let op = OpIndex(index);
            if self.jobs_to_start[index].is_some() || self.calls_start_jobs[index] {
                runs[index] = true;
            }
            let is_missing = match (&self.statuses[index], self.keys[index]) {
                (OpStatus::Failed(_), _) => true,
                (_, Some(key)) => !self.has_output(op, key, shared.store),
                (_, None) => false,
            };
            if wanted(op) && is_missing {
                runs[index] = true;
            }
            if !runs[index] || !self.reads_operands(op, shared) {
                continue;
            }
            for &operand in &self.function.plan.operands[index] {
                if let Some(operand_key) = self.keys[operand.0]
                    && !self.has_output(operand, operand_key, shared.store)
                {
                    runs[operand.0] = true;
                }
            }
        }
        runs
    }

    /// Whether running `op` reads its operands: to compute its outputs, or
    /// to start its job. Not to take a job's result, nor to stand in.
    fn reads_operands(&self, op: OpIndex, shared: &SharedContext<'_>) -> bool {
        if self.jobs_to_start[op.0].is_some() {
            return true;
        }
        match (&self.statuses[op.0], self.keys[op.0]) {
            (OpStatus::Current, Some(key)) => {
                !(self.function.function.operations[op.0].is_job()
                    && matches!(shared.jobs.status(key), JobStatus::Done(_)))
            }
            (OpStatus::Current, None)
            | (
                OpStatus::Previous
                | OpStatus::Placeholder(_)
                | OpStatus::Pending
                | OpStatus::Failed(_),
                _,
            ) => false,
        }
    }

    /// Whether `op`'s output under `key` is at hand: what stands in for it
    /// from before, a root's last output, one this pull made, or a
    /// published entry of the store.
    fn has_output(&self, op: OpIndex, key: Key, store: &CacheStore) -> bool {
        if self.volatile[op.0] {
            return self.transients.contains_key(&op);
        }
        matches!(self.statuses[op.0], OpStatus::Previous)
            || self.memory.root_outputs[op.0]
                .as_ref()
                .is_some_and(|kept| kept.key == key)
            || self.transients.contains_key(&op)
            || (self.publishes(op) && store.get(key).is_some())
    }

    /// Whether `op`'s output may be kept in the store: the plan's say, or a
    /// placeholder, which any pull may show - but never a volatile one.
    fn publishes(&self, op: OpIndex) -> bool {
        (self.function.plan.publishes[op.0]
            || matches!(self.statuses[op.0], OpStatus::Placeholder(_)))
            && !self.volatile[op.0]
    }

    fn inputs<'b>(&'b self, store: &'b CacheStore) -> OpInputs<'b> {
        OpInputs {
            transients: &self.transients,
            root_outputs: &self.memory.root_outputs,
            store,
            op_keys: &self.keys,
            sources: &self.function.function.sources,
            constant_keys: &self.function.constant_keys,
            argument_keys: self.argument_keys,
            arguments: self.arguments,
        }
    }

    fn key_context<'b>(
        &'b self,
        state: &'b SimulationState,
        pull: PullKind,
        shared: &'b SharedContext<'_>,
    ) -> KeyContext<'b> {
        KeyContext {
            inputs: self.inputs(shared.store),
            function: &self.function.function,
            config_keys: &self.function.config_keys,
            state,
            pull,
            path: self.path.clone(),
            variables: shared.variables,
            render_size: shared.render_size,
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
        let label = || failure_context(operation);
        let (outputs, mut warnings) = match operation.runs_as() {
            RunsAs::Inline(inline) => {
                let (output, warnings) =
                    self.run_in_context(module, state.reborrow(), op, key, shared, |ctx| {
                        inline.execute(ctx).with_context(label)
                    })?;
                match output {
                    OpOutput::Ready(outputs) => (outputs, warnings),
                    OpOutput::Pending => {
                        self.statuses[op.0] = OpStatus::Pending;
                        self.keys[op.0] = None;
                        return Ok(None);
                    }
                }
            }
            RunsAs::Job(job_op) => match shared.jobs.status(key) {
                JobStatus::Done(outputs) => (outputs, Vec::new()),
                // An inline spawner's: the key pass counted on it.
                JobStatus::Failed(_) | JobStatus::Running | JobStatus::NotStarted => self
                    .run_in_context(module, state.reborrow(), op, key, shared, |ctx| {
                        let job = job_op.job(ctx).with_context(label)?;
                        ctx.shared.jobs.run_at_once(key, job).with_context(label)
                    })?,
            },
        };
        {
            let inputs = self.inputs(shared.store);
            for &operand in &function.plan.operands[op.0] {
                warnings.extend(inputs.operation_warnings(operand)?);
            }
        }
        lock(&state.read().executed).push((self.path.clone(), op));
        self.memory.last_keys[op.0] = Some(key);
        Ok(self.keep(
            op,
            Arc::new(KeyedOutputs {
                key,
                outputs,
                warnings: deduplicated(warnings),
            }),
        ))
    }

    /// Runs `op` for its job, and starts it.
    fn start_job(
        &mut self,
        module: &LoadedModule,
        state: StateAccess<'_>,
        op: OpIndex,
        JobToStart { key, job_op }: JobToStart<'a>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let operation = &self.function.function.operations[op.0];
        let (job, _) = self.run_in_context(module, state, op, key, shared, |ctx| {
            job_op.job(ctx).with_context(|| failure_context(operation))
        })?;
        shared.jobs.start(key, job);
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
        let inputs = self.inputs(shared.store);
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
            self.memory.root_outputs[op.0] = Some(outputs.clone());
            return publishes.then_some(outputs);
        }
        if publishes {
            // Read from here this pull even when it is published: the store
            // may not take it.
            self.transients.insert(
                op,
                TransientOutputs {
                    outputs: outputs.outputs.iter().cloned().map(Some).collect(),
                    warnings: outputs.warnings.clone(),
                },
            );
            return Some(outputs);
        }
        // Moved, not cloned, when held here alone: an output handed over to
        // its reader is then held by the transients alone.
        let outputs = Arc::unwrap_or_clone(outputs);
        self.transients.insert(
            op,
            TransientOutputs {
                outputs: outputs.outputs.into_iter().map(Some).collect(),
                warnings: outputs.warnings,
            },
        );
        None
    }

    /// The operands' outputs the plan hands over to `reader`, out of the
    /// transients: each is read by one of its pins alone, and by no op after
    /// it.
    fn hand_over_operands(&mut self, reader: OpIndex) -> Vec<((OpIndex, usize), Option<Data>)> {
        let function = self.function;
        let handed_over = &function.plan.handed_over;
        function.function.operations[reader.0]
            .inputs()
            .into_iter()
            .filter_map(|from| match from {
                OutputPinRef::Operation { op, output }
                    if handed_over.get(&(op, output)) == Some(&reader) =>
                {
                    let data = self
                        .transients
                        .get_mut(&op)?
                        .outputs
                        .get_mut(output)?
                        .take();
                    Some(((op, output), data))
                }
                OutputPinRef::Operation { .. } | OutputPinRef::Source(_) => None,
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
                let outputs = match (&self.statuses[op.0], &self.memory.root_outputs[op.0]) {
                    (OpStatus::Pending, Some(previous))
                        if shared.jobs.mode == EvaluationMode::Live =>
                    {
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
            OutputPinRef::Source(_) => {
                let inputs = self.inputs(shared.store);
                Pulled::Ready(Some(PulledOutput {
                    data: KeyedData {
                        key: inputs.input_key(output, shared.variables, shared.render_size)?,
                        data: inputs.resolve_data(output, shared.variables, shared.render_size)?,
                    },
                    warnings: Vec::new(),
                }))
            }
        })
    }
}

/// What an error of `operation` says it was doing.
fn failure_context(operation: &Operation) -> String {
    format!("Operation \"{}\" failed", operation.display_label())
}

/// Whether an op of the call, or a function one calls, starts a job.
fn starts_jobs(jobs_to_start: &[Option<JobToStart<'_>>], calls_start_jobs: &[bool]) -> bool {
    jobs_to_start.iter().any(Option::is_some) || calls_start_jobs.contains(&true)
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
fn warmable_ops(function: &Function, calls_at_load: &[CallsAtLoad], makes_calls: bool) -> Vec<bool> {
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
    let mut seen = HashSet::new();
    warnings
        .into_iter()
        .filter(|warning| seen.insert(format!("{warning:?}")))
        .collect()
}
