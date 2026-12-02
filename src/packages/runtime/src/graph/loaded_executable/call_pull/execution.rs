//! How the pull runs an op, and keeps what it made.

use super::*;

/// What running an op gave: one entry per output, `None` for one it did
/// not compute (a call's unread output), and its warnings.
type RanOp = (Vec<Option<Data>>, Vec<Error>);

impl CallPull<'_> {
    /// Runs `op`, whose operands are at hand: starts its job, computes its
    /// outputs or makes its placeholder, and publishes what is to be.
    pub(super) fn run_ready_op(
        &mut self,
        executable: &LoadedExecutable,
        mut state: StateAccess<'_>,
        op: OpIndex,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        if let Some(job_key) = self.ops[op.0].job_to_start.take() {
            self.start_job(executable, state.reborrow(), op, job_key, shared)?;
        }
        match &self.ops[op.0].status {
            OpStatus::Current(key) => {
                let key = *key;
                self.execute_op(executable, state, op, key, shared)
            }
            OpStatus::Placeholder(placeholder) => {
                let outputs = KeyedOutputs {
                    key: placeholder.key(),
                    outputs: placeholder.outputs().into_iter().map(Some).collect(),
                    warnings: Vec::new(),
                };
                self.keep_and_publish(op, outputs, state.read(), shared);
                Ok(())
            }
            // Named after the op it failed in: one failing because an operand
            // did carries that operand's error, and the run never reaches an
            // op that failed while it was decided.
            OpStatus::Failed(error) => {
                let origin = self.failure_origin(op);
                Err(op_failure(
                    &self.function.function,
                    origin,
                    &self.function.function.code.operations[origin.0],
                    OpDoing::Running,
                    error.clone(),
                ))
            }
            // A done job standing in for the op: its outputs are kept for the
            // pull and published, as a job's own are, so that its readers
            // read them, and a root's call shows them.
            OpStatus::Previous(_) if self.ops[op.0].stands_in_with_a_done_job => {
                if let Some(outputs) = self.ops[op.0].found.clone() {
                    self.keep_and_publish(op, Arc::unwrap_or_clone(outputs), state.read(), shared);
                }
                Ok(())
            }
            OpStatus::Unkeyed | OpStatus::Previous(_) | OpStatus::Pending => Ok(()),
        }
    }

    /// Keeps `op`'s outputs for the rest of the pull, and publishes them when
    /// they may be kept and are to be published as they are made: when
    /// asked for before; a placeholder; a job's, slow to make, and what
    /// stands in for the op while its next job runs; one read while
    /// deciding; device objects, which no frame makes again; or a warm-up's.
    pub(super) fn keep_and_publish(
        &mut self,
        op: OpIndex,
        outputs: KeyedOutputs,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) {
        let decision = &self.ops[op.0];
        let publishes_when_made = decision.asked_before
            || matches!(decision.status, OpStatus::Placeholder(_))
            || self.function.function.code.operations[op.0].is_job()
            || self.function.analysis.read_while_deciding[op.0]
            || self.function.analysis.makes_device_objects[op.0]
            || self.store_access == StoreAccess::WarmUp;
        if let Some(outputs) = self.keep(op, Arc::new(outputs))
            && publishes_when_made
        {
            state.publish(shared.frame, outputs, self.function.retention_of(op));
        }
    }

    /// Runs `op`, whose status is current, and keeps its outputs under
    /// `key`, with what degrades them, publishing them when they are to be.
    /// An op calling a function that turns out pending is pending too, and
    /// keeps nothing.
    fn execute_op(
        &mut self,
        executable: &LoadedExecutable,
        mut state: StateAccess<'_>,
        op: OpIndex,
        key: Key,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let operation = &self.function.function.code.operations[op.0];
        let _scope =
            tracing::info_span!("execute", kind = <&'static str>::from(operation)).entered();
        // What it counts and its passes' GPU time are its own; a function it
        // calls enters its own ops.
        let kind = OperationKind::from(operation);
        let running_before = shared.frame.enter_op(RunningOp {
            kind,
            // Only a timed pass reads it: not worth a call path's clone
            // otherwise.
            id: shared.frame.is_timing().then(|| self.op_call_id(op)),
        });
        let timing = shared
            .op_samples
            .as_deref_mut()
            .map(|samples| (samples.start_op(), Instant::now()));
        let ran = self.execute_inline_or_job(executable, state.reborrow(), op, key, shared);
        let self_cpu_time = match (timing, shared.op_samples.as_deref_mut()) {
            (Some((calls_before, started)), Some(samples)) => {
                samples.finish_op(calls_before, started.elapsed())
            }
            _ => Duration::ZERO,
        };
        shared.frame.leave_op(running_before);
        let Some((outputs, warnings)) = ran? else {
            return Ok(());
        };
        let warnings = self.warnings_of(op, warnings, state.read(), shared)?;
        self.note_executed(op, state.read(), shared);
        self.ops[op.0].self_cpu_time = self_cpu_time;
        self.remember_key(op, key);
        let outputs = KeyedOutputs {
            key,
            outputs,
            warnings,
        };
        self.keep_and_publish(op, outputs, state.read(), shared);
        Ok(())
    }

    /// Counts `op` as executed this pull.
    fn note_executed(&mut self, op: OpIndex, state: &SimulationState, shared: &SharedContext<'_>) {
        let kind = OperationKind::from(&self.function.function.code.operations[op.0]);
        lock(&state.executed).push((self.path.clone(), op));
        (shared.store.counters()).increment_for_op(Counter::OpsExecuted, Some(kind));
        self.ops[op.0].executed = true;
    }

    /// The status of `op`, keyed by what it gives (`KeyKind::Output`), and
    /// its outputs: its operands computed, then it run at once. What it warns
    /// of goes with its plan's (`warnings_of`).
    pub(super) fn run_while_deciding(
        &mut self,
        executable: &LoadedExecutable,
        op: OpIndex,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<(OpStatus, Option<Vec<Data>>)> {
        let function = self.function;
        let operands = function.analysis.operands[op.0].iter().copied();
        if let Err(error) = self.materialize(executable, operands, state.reborrow(), shared) {
            return Ok((OpStatus::Failed(error), None));
        }
        // An operand turned out pending as it ran: a call it made waits on a
        // job.
        if let Some(status) = self.status_from_operands(op, state.read(), shared) {
            return Ok((status, None));
        }
        let operation = &function.function.code.operations[op.0];
        let RunsAs::Inline(inline) = operation.runs_as() else {
            return Err(internal_error!(
                "{op:?} is keyed by what it gives, but runs as a job"
            ));
        };
        // Its outputs are values, which take no key of their own from it.
        let runs_under = op_key(op, operation, &self.key_context(shared))?;
        let ran = self.run_in_context(
            executable,
            state.reborrow(),
            op,
            runs_under,
            shared,
            |ctx| inline.execute(ctx),
        );
        let (outputs, warnings) = match ran {
            Ok((ExecuteOutcome::Ready(outputs), warnings)) => (outputs, warnings),
            Ok((ExecuteOutcome::ReadyExceptUnread(_) | ExecuteOutcome::Pending, _)) => {
                return Err(internal_error!(
                    "{op:?} is keyed by what it gives, but makes calls"
                ));
            }
            Err(error) => return Ok((OpStatus::Failed(error), None)),
        };
        let key = output_key(op, &self.key_context(shared), &outputs)?;
        self.ops[op.0].plan_warnings.extend(warnings);
        self.note_executed(op, state.read(), shared);
        self.remember_key(op, key);
        Ok((OpStatus::Current(key), Some(outputs)))
    }

    /// What degrades `op`'s outputs: its `own` warnings, its plan's and its
    /// operands', each once - its own and its plan's located on the UiNode
    /// placing it when it is a call (`op_warnings`). Raised in the pull,
    /// whether or not its outputs are read.
    pub(super) fn warnings_of(
        &mut self,
        op: OpIndex,
        mut own: Vec<Error>,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> Result<Vec<Error>> {
        own.extend(self.ops[op.0].plan_warnings.iter().cloned());
        let operation = &self.function.function.code.operations[op.0];
        let mut own = op_warnings(operation, own);
        // A job's result, taken in a later pull than its start, reads no
        // operand: they need not be at hand.
        // TODO(Runtime) Carry what degrades a job's operands with the job, so
        // its result says it too: the run does not keep them for it, a job
        // done not reading its operands.
        let function = self.function;
        for &operand in &function.analysis.operands[op.0] {
            if self.output_at_hand(operand, state, shared) {
                own.extend(self.inputs(shared).operation_warnings(operand)?);
            }
        }
        let warnings = deduplicated(own);
        self.raised.extend(warnings.iter().cloned());
        Ok(warnings)
    }

    /// Runs `op`'s `execute`, or takes its job's result: its outputs and
    /// warnings, or `None` when a function it calls is pending, which makes
    /// it pending too.
    fn execute_inline_or_job(
        &mut self,
        executable: &LoadedExecutable,
        mut state: StateAccess<'_>,
        op: OpIndex,
        key: Key,
        shared: &mut SharedContext<'_>,
    ) -> Result<Option<RanOp>> {
        let operation = &self.function.function.code.operations[op.0];
        let function = &*self.function.function;
        let failure = |error| op_failure(function, op, operation, OpDoing::Running, error);
        match operation.runs_as() {
            RunsAs::Inline(inline) => {
                let (output, warnings) =
                    self.run_in_context(executable, state.reborrow(), op, key, shared, |ctx| {
                        inline.execute(ctx).map_err(failure)
                    })?;
                match output {
                    ExecuteOutcome::Ready(outputs) => {
                        Ok(Some((outputs.into_iter().map(Some).collect(), warnings)))
                    }
                    ExecuteOutcome::ReadyExceptUnread(outputs) => Ok(Some((outputs, warnings))),
                    ExecuteOutcome::Pending => {
                        self.ops[op.0].status = OpStatus::Pending;
                        Ok(None)
                    }
                }
            }
            // Started before, by this run when it is under an inline spawner.
            RunsAs::Job(_) => match shared.jobs.status(key) {
                JobStatus::Done(outputs) => Ok(Some((
                    outputs.iter().cloned().map(Some).collect(),
                    Vec::new(),
                ))),
                JobStatus::Failed(error) => Err(failure(error)),
                JobStatus::Running | JobStatus::NotStarted => Err(internal_error!(
                    "operation {op:?} ran before its job was done"
                )),
            },
        }
    }

    /// Runs `op` for its job, keyed `key`, and starts it.
    fn start_job(
        &mut self,
        executable: &LoadedExecutable,
        state: StateAccess<'_>,
        op: OpIndex,
        key: Key,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let operation = &self.function.function.code.operations[op.0];
        let RunsAs::Job(job_op) = operation.runs_as() else {
            return Err(internal_error!(
                "operation {op:?} starts a job but is not one"
            ));
        };
        let (job, _) = self.run_in_context(executable, state, op, key, shared, |ctx| {
            job_op.job(ctx).map_err(|error| {
                op_failure(
                    &self.function.function,
                    op,
                    operation,
                    OpDoing::Running,
                    error,
                )
            })
        })?;
        shared.jobs.start(key, OperationKind::from(operation), job);
        let started = Some(KeyInLineage {
            key,
            lineage: self.ops[op.0].lineage,
        });
        if self.memory.last_started_jobs[op.0] != started {
            Arc::make_mut(&mut self.memory).last_started_jobs[op.0] = started;
        }
        Ok(())
    }

    /// What `run` makes of `op`'s context, keyed `key`, and the warnings it
    /// gave. The context holds the calls the op's plan decided; those it did
    /// not make are put back.
    fn run_in_context<T>(
        &mut self,
        executable: &LoadedExecutable,
        mut state: StateAccess<'_>,
        op: OpIndex,
        key: Key,
        shared: &mut SharedContext<'_>,
        run: impl FnOnce(&mut GpuContext) -> Result<T>,
    ) -> Result<(T, Vec<Error>)> {
        let handed_over = self.hand_over_operands(op);
        // It holds a lent entry alone from here: the history lets go of it.
        for ((operand, _), data) in &handed_over {
            if data.is_some()
                && let Some(id) = self.lent_state(*operand)
                && let Some(history) = state.changeable()?.states.history_mut(&self.path, id)
            {
                history.release_lent();
            }
        }
        let calls = std::mem::take(&mut self.ops[op.0].calls);
        let inputs = self.inputs(shared);
        let scope = CallScope {
            executable,
            function: &self.function.function,
            seed_identities: &self.function.seed_identities,
            state,
            path: self.path.clone(),
            op,
        };
        let mut ctx = GpuContext::new(shared.reborrow(), scope, inputs, handed_over, calls, key);
        let made = run(&mut ctx);
        let warnings = ctx.take_warnings();
        let (unmade, state) = ctx.into_unmade_calls();
        put_back_calls(unmade, state);
        Ok((made?, warnings))
    }

    /// Keeps `op`'s outputs for the rest of the pull: as the call's root, or
    /// as a transient until its last reader. Returns them when they may be
    /// kept in the store.
    fn keep(&mut self, op: OpIndex, outputs: Arc<KeyedOutputs>) -> Option<Arc<KeyedOutputs>> {
        let publishes = self.publishes(op);
        if self.function.analysis.is_root[op.0] {
            self.keep_root_output(op, outputs.clone());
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

    /// The operands' outputs handed over to `reader`, out of the transients
    /// (`RunReaders::handed_over_to`): each read by one of its pins alone,
    /// and by no op the run runs after it.
    fn hand_over_operands(&mut self, reader: OpIndex) -> Vec<((OpIndex, usize), Option<Data>)> {
        let Some(handed_over) = self
            .readers
            .as_ref()
            .and_then(|readers| readers.handed_over_to.get(&reader))
        else {
            return Vec::new();
        };
        handed_over
            .iter()
            .filter_map(|&(op, output)| {
                let data = self.transients.get_mut(&op)?.hand_over(output)?;
                Some(((op, output), data))
            })
            .collect()
    }
}
