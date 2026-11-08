use super::loaded_function::LoadedFunction;
use super::state::{CallMemory, CallPath, SimulationState, StateAccess};
use super::{CallOutput, CallScope, LoadedModule, OutputPending};
use crate::graph::key_pass::{KeyContext, op_key, with_callee_leaves};
use crate::jobs::{EvaluationMode, JobStatus, Placeholder};
use crate::prelude::*;
use std::collections::HashSet;
use utils::lock;

/// One pull of one call: its keys and its transients, which live only as
/// long as the pull.
pub(super) struct CallPull<'a> {
    function: &'a LoadedFunction,
    path: CallPath,
    arguments: &'a [KeyedData],
    /// The call's memory: taken from the simulation by a step, which puts
    /// it back after; a copy a render drops.
    memory: CallMemory,
    /// This pull's outputs that are not kept past it, held until their last
    /// reader ran. One the plan hands over leaves when that last reader
    /// starts.
    transients: HashMap<OpIndex, TransientOutputs>,
    /// This pull's keys; `None` for an op that is unreachable, pending, or
    /// that the warm-up left cold.
    keys: Vec<Option<Key>>,
    /// What each op's outputs are this pull: computed, or what stands in
    /// for them while a job is not done.
    statuses: Vec<OpStatus>,
    /// Whether each op's key was asked for in an earlier pull: what its
    /// output is published on (`CacheStore::ask_for`).
    asked_before: Vec<bool>,
    /// Something this pull computed from stands in for a pending op.
    stale: bool,
}

/// What an op's outputs are this pull. Pending is a status the pull keeps,
/// never something an op sees: an op with a pending input does not run
/// (`228-Async Ops as Jobs.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpStatus {
    /// Its own, under its key.
    Current,
    /// Its job is not done: its last ready outputs, under their key.
    LastReady,
    /// Its job, or an input's, is not done: its placeholder, under the
    /// placeholder's key.
    Placeholder(Placeholder),
    /// Its job, or an input's, is not done, and nothing stands in for it:
    /// no key, never run.
    Pending,
}

/// What running one op gave.
enum Executed {
    /// Its outputs, under its key, and whether to publish them.
    Ready(Option<Arc<KeyedOutputs>>),
    /// Its outputs, computed from a call's stale output: kept under a key
    /// of their own, which its readers' keys then follow.
    Rekeyed,
    /// Its job, or a call it made, is not done.
    Pending,
}

impl<'a> CallPull<'a> {
    pub(super) fn new(
        function: &'a LoadedFunction,
        path: CallPath,
        arguments: &'a [KeyedData],
        memory: CallMemory,
    ) -> Self {
        let op_count = function.function.operations.len();
        Self {
            function,
            path,
            arguments,
            memory,
            transients: HashMap::new(),
            keys: vec![None; op_count],
            statuses: vec![OpStatus::Current; op_count],
            asked_before: vec![false; op_count],
            stale: false,
        }
    }

    /// The call's memory, for a step to put back in the simulation.
    pub(super) fn into_memory(self) -> CallMemory {
        self.memory
    }

    /// Runs the function's ops of constant inputs, into the module's warm-up
    /// frame (`LoadedModule::warm_up`).
    pub(super) fn warm_up(
        mut self,
        module: &LoadedModule,
        state: &mut SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let function = self.function;
        let plan = &function.plan;
        let warmable = warmable_ops(&function.function);
        if !warmable.iter().any(|&warmable| warmable) {
            return Ok(());
        }
        self.compute_keys(
            |op| warmable[op.0] && plan.reachable_in_step[op.0],
            state,
            shared,
        )?;
        let runs = self.ops_to_run(
            |op| plan.publishes[op.0] || plan.is_root[op.0],
            shared.store,
        );
        for (index, &runs) in runs.iter().enumerate() {
            let (Some(key), true) = (self.keys[index], runs) else {
                continue;
            };
            // An operand whose warm-up failed was left cold: so is this.
            if function.function.operations[index]
                .input_operations()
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
                Ok(Executed::Ready(Some(outputs))) => shared.frame.publish_on_submit(outputs),
                Ok(Executed::Ready(None)) => {}
                // A warm-up runs its jobs at once and calls nothing: neither
                // happens, and the frame that needs the op runs it.
                Ok(Executed::Rekeyed | Executed::Pending) => self.keys[index] = None,
                // Left cold: the frame that needs it runs it, and reports it.
                Err(_) if plan.reads_files[index] => self.keys[index] = None,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// A step pulls the output and the sinks; a render, the output alone.
    /// An op found pending as it runs - its job not done, a call's output
    /// pending - gets what stands in for it, and every key after it is
    /// computed again: its readers are keyed by what they compute from.
    pub(super) fn run(
        &mut self,
        module: &LoadedModule,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let function = self.function;
        let plan = &function.plan;
        let operations = &function.function.operations;
        let in_step = state.is_step();
        let reachable = if in_step {
            &plan.reachable_in_step
        } else {
            &plan.reachable_in_render
        };
        self.compute_keys(|op| reachable[op.0], state.read(), shared)?;
        self.ask_the_store(0, in_step, state.read(), shared);
        let wanted = |op: OpIndex| plan.is_root[op.0] && (in_step || !operations[op.0].is_sink());
        let mut ran = vec![false; operations.len()];
        let result = (|| {
            'attempt: loop {
                let runs = self.ops_to_run(wanted, shared.store);
                for (index, &runs) in runs.iter().enumerate() {
                    let (Some(key), true, false) = (self.keys[index], runs, ran[index]) else {
                        continue;
                    };
                    let op = OpIndex(index);
                    ran[index] = true;
                    let executed = self.execute_op(module, state.reborrow(), op, key, shared)?;
                    for operand in operations[index].input_operations() {
                        if plan.last_reader[operand.0] == Some(op) {
                            self.transients.remove(&operand);
                        }
                    }
                    match executed {
                        Executed::Ready(published) => {
                            let is_placeholder =
                                matches!(self.statuses[index], OpStatus::Placeholder(_));
                            if let Some(outputs) = published
                                && (self.asked_before[index] || is_placeholder)
                            {
                                state.read().keep_in_working_set(outputs.clone());
                                shared.frame.publish_on_submit(outputs);
                            }
                        }
                        Executed::Rekeyed => {
                            self.stale = true;
                            self.key_again_after(op, reachable, in_step, state.read(), shared)?;
                            continue 'attempt;
                        }
                        Executed::Pending => {
                            let (status, key) =
                                self.stand_in(op, &operations[index], shared.jobs.mode);
                            self.statuses[index] = status;
                            self.keys[index] = key;
                            self.stale = true;
                            // A placeholder runs, to make its outputs.
                            ran[index] = false;
                            self.key_again_after(op, reachable, in_step, state.read(), shared)?;
                            continue 'attempt;
                        }
                    }
                }
                return Ok(());
            }
        })();
        // What a reader that did not run left behind.
        self.transients.clear();
        result
    }

    /// Keys again every reachable op after `op`, whose key changed, and asks
    /// the store for them.
    fn key_again_after(
        &mut self,
        op: OpIndex,
        reachable: &[bool],
        in_step: bool,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        for index in op.0 + 1..self.keys.len() {
            self.keys[index] = None;
            self.statuses[index] = OpStatus::Current;
        }
        self.compute_keys(|later| later.0 > op.0 && reachable[later.0], state, shared)?;
        self.ask_the_store(op.0 + 1, in_step, state, shared);
        Ok(())
    }

    /// The key and the status of every op `include` accepts, in index order:
    /// an operand's are there before its consumer's.
    fn compute_keys(
        &mut self,
        include: impl Fn(OpIndex) -> bool,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> Result<()> {
        let function = self.function;
        for (index, operation) in function.function.operations.iter().enumerate() {
            let op = OpIndex(index);
            if !include(op) {
                continue;
            }
            let (status, key) = self.status_and_key(op, operation, state, shared)?;
            if status != OpStatus::Current {
                self.stale = true;
            }
            self.statuses[index] = status;
            self.keys[index] = key;
        }
        Ok(())
    }

    /// What `op`'s outputs are this pull, and their key: an op with a
    /// pending input stops it at its placeholder in `Live`, and is pending
    /// otherwise; an op whose job is under way and not done gets what
    /// stands in for it.
    fn status_and_key(
        &self,
        op: OpIndex,
        operation: &Operation,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> Result<(OpStatus, Option<Key>)> {
        let input_pending = operation
            .input_operations()
            .iter()
            .any(|operand| self.statuses[operand.0] == OpStatus::Pending);
        if input_pending {
            return Ok(
                match (shared.jobs.mode, operation.placeholder_while_pending()) {
                    (EvaluationMode::Live, Some(placeholder)) => (
                        OpStatus::Placeholder(placeholder),
                        Some(placeholder.key()),
                    ),
                    (EvaluationMode::Live | EvaluationMode::Await, _) => (OpStatus::Pending, None),
                },
            );
        }
        let key = {
            let ctx = self.key_context(state, shared);
            op_key(op, operation, &ctx).and_then(|key| {
                with_callee_leaves(op, key, &self.function.plan.callee_leaves[op.0], &ctx)
            })
        }
        .with_context(|| format!("Keying operation \"{}\"", operation.display_label()))?;
        if shared.jobs.is_pending(key) {
            return Ok(self.stand_in(op, operation, shared.jobs.mode));
        }
        Ok((OpStatus::Current, Some(key)))
    }

    /// What stands in for `op`'s outputs while they are pending: in `Live`,
    /// its last ready ones, else its placeholder.
    fn stand_in(
        &self,
        op: OpIndex,
        operation: &Operation,
        mode: EvaluationMode,
    ) -> (OpStatus, Option<Key>) {
        match mode {
            EvaluationMode::Await => (OpStatus::Pending, None),
            EvaluationMode::Live => {
                if let Some(last_ready) = &self.memory.last_ready[op.0] {
                    return (OpStatus::LastReady, Some(last_ready.key));
                }
                match operation.placeholder_while_pending() {
                    Some(placeholder) => (
                        OpStatus::Placeholder(placeholder),
                        Some(placeholder.key()),
                    ),
                    None => (OpStatus::Pending, None),
                }
            }
        }
    }

    /// Asks the store for every key from op `first` on whose output may be
    /// kept: notes which were asked for before, keeps what it holds in the
    /// working set, and adopts or publishes each root's. A render only
    /// looks, and publishes no op output: what it asks for is its step's,
    /// or an export's that nobody asks for again.
    fn ask_the_store(
        &mut self,
        first: usize,
        in_step: bool,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) {
        let plan = &self.function.plan;
        for (index, key) in self.keys.clone().into_iter().enumerate().skip(first) {
            let (Some(key), true) = (key, plan.publishes[index]) else {
                continue;
            };
            let (published, asked_before) = if in_step {
                shared.store.ask_for(key)
            } else {
                (shared.store.get(key), false)
            };
            self.asked_before[index] = asked_before;
            // What this simulation uses stays in the store, read this pull
            // or not: an op upstream of a hit is never asked for.
            if let Some(published) = &published {
                state.keep_in_working_set(published.clone());
            }
            if plan.is_root[index] {
                let root = OpIndex(index);
                match published {
                    Some(published) => self.adopt_published_root(root, published),
                    None if asked_before => self.publish_own_root(root, key, state, shared),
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

    /// Which ops run: a `wanted` op whose output is not at hand, then each
    /// operand of something that runs whose output is not at hand either.
    /// A consumer comes after its operands, so one walk back from the end
    /// decides it; an output at hand cuts its whole upstream, and so does
    /// what stands in for a pending op.
    fn ops_to_run(&self, wanted: impl Fn(OpIndex) -> bool, store: &CacheStore) -> Vec<bool> {
        let operations = &self.function.function.operations;
        let mut runs = vec![false; operations.len()];
        for index in (0..operations.len()).rev() {
            let Some(key) = self.keys[index] else {
                continue;
            };
            let op = OpIndex(index);
            if wanted(op) && !self.has_output(op, key, store) {
                runs[index] = true;
            }
            if !runs[index] || self.statuses[index] != OpStatus::Current {
                continue;
            }
            for operand in operations[index].input_operations() {
                if let Some(operand_key) = self.keys[operand.0]
                    && !self.has_output(operand, operand_key, store)
                {
                    runs[operand.0] = true;
                }
            }
        }
        runs
    }

    /// Whether `op`'s output under `key` is at hand: a root's last output,
    /// its last ready output, one this pull made, or a published entry of
    /// the store.
    fn has_output(&self, op: OpIndex, key: Key, store: &CacheStore) -> bool {
        let is_under_key =
            |kept: &Option<Arc<KeyedOutputs>>| kept.as_ref().is_some_and(|kept| kept.key == key);
        let may_be_published = self.function.plan.publishes[op.0]
            || matches!(self.statuses[op.0], OpStatus::Placeholder(_));
        is_under_key(&self.memory.root_outputs[op.0])
            || is_under_key(&self.memory.last_ready[op.0])
            || self.transients.contains_key(&op)
            || (may_be_published && store.get(key).is_some())
    }

    fn inputs<'b>(&'b self, store: &'b CacheStore) -> OpInputs<'b> {
        OpInputs {
            transients: &self.transients,
            root_outputs: &self.memory.root_outputs,
            last_ready: &self.memory.last_ready,
            store,
            keys: &self.keys,
            sources: &self.function.function.sources,
            constant_keys: &self.function.constant_keys,
            arguments: self.arguments,
        }
    }

    fn key_context<'b>(
        &'b self,
        state: &'b SimulationState,
        shared: &'b SharedContext<'_>,
    ) -> KeyContext<'b> {
        KeyContext {
            inputs: self.inputs(shared.store),
            config_keys: &self.function.config_keys,
            state,
            path: self.path,
            variables: shared.variables,
            render_size: shared.render_size,
            audio_capture: shared.audio_capture,
            files_root: shared.files_root,
        }
    }

    /// Runs one op - or makes its placeholder - and keeps its outputs under
    /// `key`: as the call's root, or as a transient until its last reader.
    /// Returns them when the plan publishes them, for the caller to publish.
    /// Its operands' outputs must be at hand; the ones the plan hands over
    /// leave the transients for the op, which owns them and drops them
    /// after. What degrades its outputs comes along: the op's own warnings,
    /// its calls' and its operands'. A job it hands off runs through the
    /// pull's jobs, and its result, when done, is the op's outputs, kept as
    /// its last ready ones too.
    fn execute_op(
        &mut self,
        module: &LoadedModule,
        mut state: StateAccess<'_>,
        op: OpIndex,
        key: Key,
        shared: &mut SharedContext<'_>,
    ) -> Result<Executed> {
        let function = self.function;
        let operation = &function.function.operations[op.0];
        if let OpStatus::Placeholder(placeholder) = self.statuses[op.0] {
            let outputs = KeyedOutputs {
                key,
                outputs: placeholder.outputs(),
                warnings: Vec::new(),
            };
            return Ok(Executed::Ready(self.keep(op, outputs, true)));
        }
        let handed_over = self.hand_over_operands(op);
        let (outputs, mut warnings, stale_calls, from_job) = {
            let inputs = self.inputs(shared.store);
            let scope = CallScope {
                module,
                function: &function.function,
                state: state.reborrow(),
                path: self.path,
                op,
            };
            let mut ctx = GpuContext::new(shared.reborrow(), scope, inputs, handed_over, key);
            let executed = operation.execute(&mut ctx);
            let (outputs, from_job) = match executed {
                Ok(Execution::Ready(outputs)) => (Ok(outputs), false),
                Ok(Execution::Job(job)) => match ctx.shared.jobs.run(key, job) {
                    JobStatus::Done(result) => (result, true),
                    JobStatus::Pending => return Ok(Executed::Pending),
                },
                Err(error) if error.find::<OutputPending>().is_some() => {
                    return Ok(Executed::Pending);
                }
                Err(error) => (Err(error), false),
            };
            let outputs = outputs
                .with_context(|| format!("Operation \"{}\" failed", operation.display_label()))?;
            (
                outputs,
                ctx.take_warnings(),
                ctx.take_stale_calls(),
                from_job,
            )
        };
        {
            let inputs = self.inputs(shared.store);
            for operand in operation.input_operations() {
                warnings.extend(inputs.operation_warnings(operand)?);
            }
        }
        lock(&state.read().executed).push((self.path, op));
        if !stale_calls.is_empty() {
            // Keyed by what it computed from, which its own key does not
            // say: the next pull runs it again.
            let key = Key::of(&(key, stale_calls));
            self.keys[op.0] = Some(key);
            let outputs = KeyedOutputs {
                key,
                outputs,
                warnings: deduplicated(warnings),
            };
            self.keep(op, outputs, false);
            return Ok(Executed::Rekeyed);
        }
        let outputs = KeyedOutputs {
            key,
            outputs,
            warnings: deduplicated(warnings),
        };
        if from_job {
            let outputs = Arc::new(outputs);
            self.memory.last_ready[op.0] = Some(outputs.clone());
            return Ok(Executed::Ready(self.keep(
                op,
                Arc::unwrap_or_clone(outputs),
                function.plan.publishes[op.0],
            )));
        }
        Ok(Executed::Ready(self.keep(
            op,
            outputs,
            function.plan.publishes[op.0],
        )))
    }

    /// Keeps `op`'s outputs for the rest of the pull: as the call's root, or
    /// as a transient until its last reader. Returns them when they are to
    /// be published.
    fn keep(
        &mut self,
        op: OpIndex,
        outputs: KeyedOutputs,
        publish: bool,
    ) -> Option<Arc<KeyedOutputs>> {
        if self.function.plan.is_root[op.0] {
            let outputs = Arc::new(outputs);
            self.memory.root_outputs[op.0] = Some(outputs.clone());
            return publish.then_some(outputs);
        }
        if publish {
            let outputs = Arc::new(outputs);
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
        // Moved, not cloned: an output handed over to its reader is then
        // held by the transients alone.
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
    /// is pending shows its previous output, an error carrying
    /// [`OutputPending`] when it has none.
    pub(super) fn output(&self, shared: &SharedContext<'_>) -> Result<Option<CallOutput>> {
        let Some(output) = self.function.function.output else {
            return Ok(None);
        };
        Ok(match output {
            OutputPinRef::Operation { op, output } => {
                let Some(outputs) = &self.memory.root_outputs[op.0] else {
                    if self.statuses[op.0] == OpStatus::Pending {
                        return Err(internal_error!("the call's output is pending")
                            .attach(OutputPending));
                    }
                    return Ok(None);
                };
                let data = outputs.output(op, output)?.clone();
                Some(CallOutput {
                    data: KeyedData {
                        key: Key::of(&(outputs.key, output)),
                        data,
                    },
                    warnings: outputs.warnings.clone(),
                    stale: self.stale,
                })
            }
            OutputPinRef::Source(_) => {
                let inputs = self.inputs(shared.store);
                Some(CallOutput {
                    data: KeyedData {
                        key: inputs.input_key(output, shared.variables, shared.render_size)?,
                        data: inputs.resolve_data(output, shared.variables, shared.render_size)?,
                    },
                    warnings: Vec::new(),
                    stale: false,
                })
            }
        })
    }
}

/// The ops instantiation may run: warmable kinds whose inputs are all
/// constants or other such ops. In index order, so an op's inputs are
/// classified before it.
fn warmable_ops(function: &Function) -> Vec<bool> {
    let mut warmable = vec![false; function.operations.len()];
    for (index, operation) in function.operations.iter().enumerate() {
        warmable[index] = operation.is_warmable()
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
