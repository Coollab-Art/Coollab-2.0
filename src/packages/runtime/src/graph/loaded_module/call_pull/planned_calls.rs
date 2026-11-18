//! The calls an op's plan decides: planning them, deciding each as a pull
//! of its own, and making them (`243-Planned Calls.md`).

use super::*;

/// The calls an op's plan decided.
#[derive(Default)]
pub(crate) struct DecidedCalls<'a> {
    pub(crate) calls: Vec<DecidedCall<'a>>,
    /// The one whose output is the op's (`Planned::Calls::output`).
    pub(crate) output: Option<usize>,
}

impl DecidedCalls<'_> {
    pub(super) fn have_work(&self) -> bool {
        self.calls.iter().any(DecidedCall::has_work_of_its_own)
    }
}

/// A call an op's plan decided, and what became of it.
pub(crate) struct DecidedCall<'a> {
    arguments: Vec<Argument>,
    state: CallState<'a>,
}

/// A planned call, its pins resolved, which the pull decides.
struct CallToDecide {
    callee: usize,
    arguments: Vec<Argument>,
    half: CallHalf,
}

/// An argument of a decided call: a planned one, its pin resolved.
#[derive(Debug, Clone)]
enum Argument {
    Pin(Operand),
    Data(KeyedData),
    OutputOf(usize),
}

enum CallState<'a> {
    /// Decided, not made yet: its pull, which holds its memory until it runs
    /// or the pull deciding it ends.
    Decided(Box<CallPull<'a>>),
    /// Made, or never to be: its output, `None` when it turned out pending,
    /// or an earlier call it reads was.
    Made(Option<KeyedData>),
}

/// What a call's output is keyed by, once it is decided.
enum DecidedOutputKey {
    Keyed(Key),
    Pending,
    Failed(Error),
}

impl DecidedCall<'_> {
    pub(super) fn has_work_of_its_own(&self) -> bool {
        match &self.state {
            CallState::Decided(pull) => pull.has_work_of_its_own,
            CallState::Made(_) => false,
        }
    }

    fn output_key(&self, shared: &SharedContext<'_>) -> DecidedOutputKey {
        match &self.state {
            CallState::Decided(pull) => pull.decided_output_key(shared),
            CallState::Made(None) => DecidedOutputKey::Pending,
            CallState::Made(Some(output)) => DecidedOutputKey::Keyed(output.key),
        }
    }
}

/// What making a planned call gave: its output, `None` while pending, and
/// what degrades it, the first time it is made.
pub(crate) struct MadeCall {
    pub output: Option<KeyedData>,
    pub warnings: Vec<Error>,
}

/// Makes the `index`-th of `calls` once: runs its decided pull, its
/// arguments read through `resolve` - the caller's pins - or from the
/// earlier calls it reads, made first.
pub(crate) fn make_call(
    calls: &mut [DecidedCall<'_>],
    index: usize,
    module: &LoadedModule,
    mut state: StateAccess<'_>,
    shared: &mut SharedContext<'_>,
    resolve: &dyn Fn(Operand) -> Result<Data>,
) -> Result<MadeCall> {
    let call = calls
        .get_mut(index)
        .with_internal_context(|| format!("no call {index} was planned"))?;
    if let CallState::Made(output) = &call.state {
        return Ok(MadeCall {
            output: output.clone(),
            warnings: Vec::new(),
        });
    }
    // Put back when an earlier call it reads turns out pending: it may be
    // made again.
    let arguments = std::mem::take(&mut call.arguments);
    let mut warnings = Vec::new();
    let mut data = Vec::with_capacity(arguments.len());
    for argument in &arguments {
        data.push(match argument {
            Argument::Pin(from) => resolve(*from)?,
            Argument::Data(argument) => argument.data.clone(),
            Argument::OutputOf(earlier) => {
                let made = make_call(calls, *earlier, module, state.reborrow(), shared, resolve)?;
                warnings.extend(made.warnings);
                let Some(output) = made.output else {
                    calls[index].arguments = arguments;
                    return Ok(MadeCall {
                        output: None,
                        warnings,
                    });
                };
                output.data
            }
        });
    }
    let CallState::Decided(mut pull) =
        std::mem::replace(&mut calls[index].state, CallState::Made(None))
    else {
        return Err(internal_error!("call {index} was made while making it"));
    };
    for (argument, data) in pull.arguments.iter_mut().zip(data) {
        argument.data = Some(data);
    }
    let output = match pull.run_and_put_back(module, state, shared)? {
        Pulled::Ready(output) => {
            let output = output.internal_context("a called function has no output")?;
            warnings.extend(output.warnings);
            Some(output.data)
        }
        Pulled::Pending => None,
    };
    calls[index].state = CallState::Made(output.clone());
    Ok(MadeCall { output, warnings })
}

/// Puts back, in a step, the memory of the decided `calls` not made - a made
/// call put its own back - and gives their paths.
pub(super) fn put_back_calls(
    calls: Vec<DecidedCall<'_>>,
    mut state: StateAccess<'_>,
) -> Vec<CallPath> {
    let mut unmade = Vec::new();
    for call in calls {
        if let CallState::Decided(pull) = call.state {
            unmade.push(pull.path.clone());
            pull.put_back(state.reborrow());
        }
    }
    unmade
}

impl<'a> CallPull<'a> {
    /// Keeps the `outputs` `op`'s plan gave, as it would had it run: a plan
    /// that resolves the op runs it.
    pub(super) fn keep_planned_outputs(
        &mut self,
        op: OpIndex,
        outputs: Vec<Data>,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let Some(key) = self.ops[op.0].status.key() else {
            return Ok(());
        };
        if self.output_at_hand(op, state, shared) {
            return Ok(());
        }
        let outputs = KeyedOutputs {
            key,
            outputs,
            warnings: self.warnings_of(op, Vec::new(), state, shared)?,
        };
        self.keep_and_publish(op, outputs, state, shared);
        Ok(())
    }

    /// The status of `op`, which makes calls, and its outputs when its plan
    /// gave them: its plan inputs computed, its plan made, and each call it
    /// planned decided. Keyed by what its plan chose and its calls' outputs
    /// (`planned_key`).
    pub(super) fn plan_op(
        &mut self,
        module: &'a LoadedModule,
        op: OpIndex,
        operation: &'a Operation,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<(OpStatus, Option<Vec<Data>>)> {
        let producers = self.function.analysis.plan_inputs[op.0]
            .iter()
            .filter_map(Operand::op);
        if let Err(error) = self.materialize(module, producers, state.reborrow(), shared) {
            return Ok((OpStatus::Failed(error), None));
        }
        // A plan input turned out pending as it ran: a call it made waits on
        // a job.
        if let Some(status) = self.status_from_operands(op, state.read(), shared) {
            return Ok((status, None));
        }
        let (plan, warnings) = {
            let pull = self.pull_kind(&state);
            let mut ctx = PlanContext {
                inputs: self.inputs(shared),
                state: state.reborrow(),
                function: &self.function.function,
                path: &self.path,
                op,
                pull,
                mode: shared.jobs.mode,
                warnings: Vec::new(),
            };
            let plan = operation.plan(&mut ctx);
            (plan, ctx.warnings)
        };
        let CallPlan {
            choice,
            planned,
            ticks,
        } = match plan {
            Ok(plan) => plan,
            Err(error) => return Ok((OpStatus::Failed(error), None)),
        };
        self.ops[op.0].plan_warnings = warnings;
        if let Err(error) = self.run_ticks(module, op, ticks, state.reborrow(), shared) {
            return Ok((OpStatus::Failed(error), None));
        }
        let (calls, output) = match planned {
            Planned::Outputs(outputs) => {
                let key = planned_key(op, &self.key_context(state.read(), shared), choice, &[])?;
                return Ok((OpStatus::Current(key), Some(outputs)));
            }
            Planned::Calls { calls, output } => (calls, output),
        };
        verify_plan(&calls, output)?;
        let output_keys = match self.decide_calls(module, op, calls, state.reborrow(), shared) {
            Ok(output_keys) => output_keys,
            Err(status) => return Ok((status, None)),
        };
        self.ops[op.0].calls.output = output;
        let key = planned_key(
            op,
            &self.key_context(state.read(), shared),
            choice,
            &output_keys,
        )?;
        Ok((OpStatus::Current(key), None))
    }

    /// Decides each of `calls`, which `op` plans, keeping them with it: their
    /// outputs' keys, or the status `op` takes when one is pending - what
    /// stands in for it - or failed.
    fn decide_calls(
        &mut self,
        module: &'a LoadedModule,
        op: OpIndex,
        calls: Vec<PlannedCall>,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> std::result::Result<Vec<Key>, OpStatus> {
        let mut decided: Vec<DecidedCall<'a>> = Vec::with_capacity(calls.len());
        let mut output_keys = Vec::with_capacity(calls.len());
        let mut pending = false;
        let mut failed = None;
        for call in calls {
            let call = self.with_pins_resolved(op, call).and_then(|call| {
                self.decide_call(module, op, call, &mut decided, state.reborrow(), shared)
            });
            match call {
                Ok(call) => {
                    match call.output_key(shared) {
                        DecidedOutputKey::Keyed(key) => output_keys.push(key),
                        DecidedOutputKey::Pending => pending = true,
                        DecidedOutputKey::Failed(error) => {
                            failed.get_or_insert(error);
                        }
                    }
                    decided.push(call);
                }
                Err(error) => {
                    failed.get_or_insert(error);
                    break;
                }
            }
        }
        self.ops[op.0].calls.calls = decided;
        if let Some(error) = failed {
            return Err(OpStatus::Failed(error));
        }
        if pending {
            return Err(self.stand_in(op, state.read(), shared));
        }
        Ok(output_keys)
    }

    /// `call`, each pin it passes resolved to what feeds it
    /// (`Planner::argument_pins`); a `Whole` call in an output half pulls
    /// its callee's output half too.
    fn with_pins_resolved(&self, op: OpIndex, call: PlannedCall) -> Result<CallToDecide> {
        let argument_pins = &self.function.analysis.argument_pins[op.0];
        let arguments = call
            .arguments
            .into_iter()
            .map(|argument| {
                Ok(match argument {
                    PlannedArgument::Pin(index) => {
                        Argument::Pin(*argument_pins.get(index).with_internal_context(|| {
                            format!("the op has no argument pin {index}")
                        })?)
                    }
                    PlannedArgument::Data(data) => Argument::Data(data),
                    PlannedArgument::OutputOf(earlier) => Argument::OutputOf(earlier),
                })
            })
            .collect::<Result<_>>()?;
        Ok(CallToDecide {
            callee: call.callee,
            arguments,
            half: match (call.half, self.half) {
                (CallHalf::Whole, CallHalf::Output) => CallHalf::Output,
                (half, _) => half,
            },
        })
    }

    /// Decides `call`, which `op` plans after the `earlier` ones: a pull of
    /// its callee, keyed by its arguments' keys, given the data of those its
    /// callee reads while deciding.
    fn decide_call(
        &mut self,
        module: &'a LoadedModule,
        op: OpIndex,
        call: CallToDecide,
        earlier: &mut [DecidedCall<'a>],
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<DecidedCall<'a>> {
        let pending = |arguments| DecidedCall {
            arguments,
            state: CallState::Made(None),
        };
        let CallToDecide {
            callee,
            arguments,
            half,
        } = call;
        let (function_id, path) = self.path.call_at(&self.function.function, op, callee)?;
        let callee = module.function(function_id)?;
        let Some(keyed) = self.argument_keys(&arguments, earlier, shared)? else {
            return Ok(pending(arguments));
        };
        let Some(keyed) = self.with_data_read_while_deciding(
            module,
            op,
            &arguments,
            callee,
            keyed,
            earlier,
            state.reborrow(),
            shared,
        )?
        else {
            return Ok(pending(arguments));
        };
        let memory = state.call_memory(&path, callee);
        let pull = CallPull::new(callee, path, keyed, memory, self.store_access, half)
            .decided(module, state, shared)?;
        Ok(DecidedCall {
            arguments,
            state: CallState::Decided(Box::new(pull)),
        })
    }

    /// Runs `ticks`, the steps of its callee `op` makes before its calls are
    /// decided, one after the other: each decided as a pull of its own, then
    /// run at once, so the next one reads the state it wrote.
    // TODO(Runtime) a tick pending is not run again when its step is
    // finished (`Await`): its sinks skipped, it writes no state.
    fn run_ticks(
        &mut self,
        module: &'a LoadedModule,
        op: OpIndex,
        ticks: Vec<PlannedCall>,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        if ticks.is_empty() {
            return Ok(());
        }
        let producers = self.function.analysis.argument_pins[op.0]
            .iter()
            .filter_map(Operand::op);
        self.materialize(module, producers, state.reborrow(), shared)?;
        for tick in ticks {
            let outer = state.changeable()?.begin_tick();
            let ran = self.run_tick(module, op, tick, state.reborrow(), shared);
            state.changeable()?.end_tick(outer);
            ran?;
        }
        Ok(())
    }

    fn run_tick(
        &mut self,
        module: &'a LoadedModule,
        op: OpIndex,
        tick: PlannedCall,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let call = self.with_pins_resolved(op, tick)?;
        let decided = self.decide_call(module, op, call, &mut [], state.reborrow(), shared)?;
        // An argument pending: nothing to step with.
        let CallState::Decided(mut pull) = decided.state else {
            return Ok(());
        };
        let data = {
            let inputs = self.inputs(shared);
            decided
                .arguments
                .iter()
                .map(|argument| match argument {
                    Argument::Pin(from) => inputs.resolve_data(*from),
                    Argument::Data(data) => Ok(data.data.clone()),
                    Argument::OutputOf(_) => {
                        Err(internal_error!("a tick reads the output of another call"))
                    }
                })
                .collect::<Result<Vec<_>>>()
        };
        let data = match data {
            Ok(data) => data,
            Err(error) => {
                pull.put_back(state);
                return Err(error);
            }
        };
        for (argument, data) in pull.arguments.iter_mut().zip(data) {
            argument.data = Some(data);
        }
        pull.run_and_put_back(module, state, shared)?;
        Ok(())
    }

    /// The keys of a call's `arguments`, `None` when one is an `earlier`
    /// call's output, pending or failed.
    fn argument_keys(
        &self,
        arguments: &[Argument],
        earlier: &[DecidedCall<'a>],
        shared: &SharedContext<'_>,
    ) -> Result<Option<Vec<CallArgument>>> {
        let mut keyed = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let key = match argument {
                Argument::Pin(from) => self.inputs(shared).input_key(*from)?,
                Argument::Data(data) => data.key,
                Argument::OutputOf(index) => match earlier
                    .get(*index)
                    .with_internal_context(|| format!("call {index} is read before it is planned"))?
                    .output_key(shared)
                {
                    DecidedOutputKey::Keyed(key) => key,
                    DecidedOutputKey::Pending | DecidedOutputKey::Failed(_) => return Ok(None),
                },
            };
            keyed.push(CallArgument { key, data: None });
        }
        Ok(Some(keyed))
    }

    /// `keyed`, given the data of the `arguments` `callee` reads while
    /// deciding: a pin's producer run ahead, an `earlier` call made ahead.
    /// `None` when one turns out pending.
    #[expect(
        clippy::too_many_arguments,
        reason = "the call, its callee and its arguments, and the pull's handles"
    )]
    fn with_data_read_while_deciding(
        &mut self,
        module: &LoadedModule,
        op: OpIndex,
        arguments: &[Argument],
        callee: &LoadedFunction,
        mut keyed: Vec<CallArgument>,
        earlier: &mut [DecidedCall<'a>],
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<Option<Vec<CallArgument>>> {
        for &slot in &callee.parameters_read_while_deciding {
            let argument = arguments
                .get(slot)
                .with_internal_context(|| format!("no argument at slot {slot} is passed"))?;
            let data = match argument {
                Argument::Pin(from) => {
                    if let Some(producer) = from.op() {
                        self.materialize(module, [producer], state.reborrow(), shared)?;
                        if self.ops[producer.0].status.key().is_none() {
                            return Ok(None);
                        }
                    }
                    self.inputs(shared).resolve_data(*from)?
                }
                Argument::Data(data) => data.data.clone(),
                Argument::OutputOf(index) => {
                    let made = {
                        let inputs = self.inputs(shared);
                        make_call(earlier, *index, module, state.reborrow(), shared, &|from| {
                            inputs.resolve_data(from)
                        })?
                    };
                    self.ops[op.0].plan_warnings.extend(made.warnings);
                    let Some(output) = made.output else {
                        return Ok(None);
                    };
                    output.data
                }
            };
            keyed[slot].data = Some(data);
        }
        Ok(Some(keyed))
    }

    /// Runs, while deciding, what the `producers` need to have their outputs
    /// at hand: what an op's plan reads.
    pub(super) fn materialize(
        &mut self,
        module: &LoadedModule,
        producers: impl IntoIterator<Item = OpIndex>,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let mut wanted = Vec::new();
        for producer in producers {
            if self.ops[producer.0].status.key().is_some()
                && !self.output_at_hand(producer, state.read(), shared)
            {
                wanted.push(producer);
            }
        }
        let Some(last) = wanted.iter().map(|op| op.0).max() else {
            return Ok(());
        };
        let needs = self.walk_needs(
            |op| wanted.contains(&op),
            false,
            last + 1,
            state.read(),
            shared,
        );
        for (index, need) in needs.into_iter().enumerate() {
            if need == Need::Runs {
                self.run_op(module, state.reborrow(), OpIndex(index), shared)?;
            }
        }
        Ok(())
    }

    /// `CallPull::has_work_of_its_own`, once every op is decided.
    pub(super) fn find_work_of_its_own(
        &mut self,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> bool {
        let steps = self.store_access != StoreAccess::Render && self.half != CallHalf::Output;
        let analysis = &self.function.analysis;
        (0..self.ops.len()).any(|index| {
            let sink_to_run = steps
                && analysis.is_root[index]
                && self.function.function.operations[index].is_sink()
                && match &self.ops[index].status {
                    OpStatus::Failed(_) => true,
                    OpStatus::Current(_) => !self.output_at_hand(OpIndex(index), state, shared),
                    OpStatus::Unkeyed
                    | OpStatus::Previous(_)
                    | OpStatus::Placeholder(_)
                    | OpStatus::Pending => false,
                };
            let decision = &self.ops[index];
            sink_to_run || decision.job_to_start.is_some() || decision.calls.have_work()
        })
    }

    /// What the call's output is keyed by, once decided.
    fn decided_output_key(&self, shared: &SharedContext<'_>) -> DecidedOutputKey {
        let Some(output) = self.function.function.output_pin() else {
            return DecidedOutputKey::Failed(internal_error!("a called function has no output"));
        };
        match output {
            Operand::Op { op, output } => {
                if self.reused {
                    return match &self.memory.root_outputs[op.0] {
                        Some(outputs) => DecidedOutputKey::Keyed(outputs.key.of_output(output)),
                        None => DecidedOutputKey::Failed(internal_error!(
                            "a reused call's output op kept no output"
                        )),
                    };
                }
                let status = &self.ops[op.0].status;
                if let Some(key) = status.key() {
                    return DecidedOutputKey::Keyed(key.of_output(output));
                }
                match status {
                    OpStatus::Failed(error) => DecidedOutputKey::Failed(error.clone()),
                    OpStatus::Unkeyed => DecidedOutputKey::Failed(internal_error!(
                        "a called function's output op was not decided"
                    )),
                    OpStatus::Pending
                    | OpStatus::Current(_)
                    | OpStatus::Previous(_)
                    | OpStatus::Placeholder(_) => DecidedOutputKey::Pending,
                }
            }
            Operand::Constant(_) | Operand::Parameter(_) | Operand::Variable(_) => {
                match self.inputs(shared).input_key(output) {
                    Ok(key) => DecidedOutputKey::Keyed(key),
                    Err(error) => DecidedOutputKey::Failed(error),
                }
            }
        }
    }

    /// Makes the calls of `op` with work of their own, `op` itself not
    /// running: its output stays as it is, and their jobs start, their
    /// sinks run.
    pub(super) fn make_calls_with_work(
        &mut self,
        module: &LoadedModule,
        mut state: StateAccess<'_>,
        op: OpIndex,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let mut calls = std::mem::take(&mut self.ops[op.0].calls.calls);
        let made = (|| {
            let inputs = self.inputs(shared);
            for index in 0..calls.len() {
                if calls[index].has_work_of_its_own() {
                    make_call(
                        &mut calls,
                        index,
                        module,
                        state.reborrow(),
                        shared,
                        &|from| inputs.resolve_data(from),
                    )?;
                }
            }
            Ok(())
        })();
        self.ops[op.0].calls.calls = calls;
        made
    }
}

/// Refuses a plan whose call reads the output of itself or of a later call,
/// which would make it wait on itself, or that names as the op's output a
/// call it does not plan: bugs of its planner.
fn verify_plan(calls: &[PlannedCall], output: Option<usize>) -> Result<()> {
    if let Some(output) = output
        && output >= calls.len()
    {
        return Err(internal_error!(
            "the plan names call {output} as its output, of {} calls",
            calls.len()
        ));
    }
    for (index, call) in calls.iter().enumerate() {
        for argument in &call.arguments {
            if let PlannedArgument::OutputOf(earlier) = argument
                && *earlier >= index
            {
                return Err(internal_error!(
                    "planned call {index} reads the output of call {earlier}, which is not an earlier one"
                ));
            }
        }
    }
    Ok(())
}
