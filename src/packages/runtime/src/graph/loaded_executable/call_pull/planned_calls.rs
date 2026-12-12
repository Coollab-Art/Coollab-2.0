//! The calls an op's plan decides: planning them, deciding each as a pull
//! of its own, and making them (`243-Planned Calls.md`).

use super::*;
use slots::InheritedRole;
use slots::prelude::{IntegerValue, Value};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// The calls an op's plan decided.
#[derive(Default)]
pub(crate) struct DecidedCalls<'a> {
    pub(crate) calls: Vec<DecidedCall<'a>>,
    /// The one whose outputs are the op's (`Planned::Calls::output`).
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
    /// The runs of states its outputs derive from, once decided: `None`
    /// when it was not, an earlier call it reads pending.
    lineage: Option<Lineage>,
}

/// A planned call, its pins resolved, which the pull decides.
struct CallToDecide {
    callee: CallIndex,
    arguments: Vec<Argument>,
    scope: PullScope,
    outputs_read: CallOutputsRead,
}

/// Which of its callee's outputs a call computes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallOutputsRead {
    /// Every one: its op's `execute`, or a later call, reads them.
    Every,
    /// Those of its op's outputs read this pull: the call whose outputs are
    /// its op's (`Planned::Calls::output`).
    ReadByItsOp,
}

/// An argument of a decided call: a planned one, its pin resolved.
#[derive(Debug, Clone)]
enum Argument {
    Pin(Operand),
    Data(KeyedData),
    OutputOf { call: usize, output: usize },
}

/// One per output of a made call's callee, those it did not compute absent.
type CallOutputs = Vec<Option<KeyedData>>;

enum CallState<'a> {
    /// Decided, not made yet: its pull, which holds its memory until it runs
    /// or the pull deciding it ends.
    Decided(Box<CallPull<'a>>),
    /// Made, or never to be: its outputs, `None` when it turned out pending,
    /// or an earlier call it reads was.
    Made(Option<CallOutputs>),
}

/// What a call's outputs are keyed by, once it is decided.
enum DecidedOutputKeys {
    /// Pending before it was decided, an earlier call it reads pending: no
    /// output has a key yet.
    AllPending,
    /// One per output of its callee.
    PerOutput(Vec<DecidedOutputKey>),
}

/// What one of a call's outputs is keyed by, once the call is decided.
enum DecidedOutputKey {
    Keyed(Key),
    /// Not computed: nothing reads it.
    Unread,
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

    fn output_keys(&self, shared: &SharedContext<'_>) -> DecidedOutputKeys {
        match &self.state {
            CallState::Decided(pull) => {
                DecidedOutputKeys::PerOutput(pull.decided_output_keys(shared))
            }
            CallState::Made(None) => DecidedOutputKeys::AllPending,
            CallState::Made(Some(outputs)) => DecidedOutputKeys::PerOutput(
                outputs
                    .iter()
                    .map(|output| match output {
                        Some(output) => DecidedOutputKey::Keyed(output.key),
                        None => DecidedOutputKey::Unread,
                    })
                    .collect(),
            ),
        }
    }

    /// What its output at `output` is keyed by.
    fn output_key(&self, output: usize, shared: &SharedContext<'_>) -> DecidedOutputKey {
        match &self.state {
            CallState::Decided(pull) => pull.decided_output_key_at(output, shared),
            CallState::Made(None) => DecidedOutputKey::Pending,
            CallState::Made(Some(outputs)) => match outputs.get(output) {
                Some(Some(made)) => DecidedOutputKey::Keyed(made.key),
                Some(None) => DecidedOutputKey::Unread,
                None => DecidedOutputKey::Failed(read_past_its_outputs(output, outputs.len())),
            },
        }
    }

    /// Its outputs once made, `None` while pending or not made.
    fn made_outputs(&self) -> Option<&CallOutputs> {
        match &self.state {
            CallState::Made(outputs) => outputs.as_ref(),
            CallState::Decided(_) => None,
        }
    }
}

/// A call read at its output `output`, of `count`: our bug.
fn read_past_its_outputs(output: usize, count: usize) -> Error {
    internal_error!("a call is read at its output {output}, of {count}")
}

/// What an output nothing reads keys its call's op by: its place in the
/// call's outputs, not what it would hold.
static UNREAD_OUTPUT_KEY: LazyLock<Key> = LazyLock::new(|| Key::of(&"an output nothing reads"));

/// What making a planned call gave: its outputs, kept with the call, `None`
/// while pending, and what degrades them, the first time it is made.
pub(crate) struct MadeCall<'c> {
    pub outputs: Option<&'c CallOutputs>,
    pub warnings: Vec<Error>,
}

impl MadeCall<'_> {
    /// Its output at `output`, `None` while pending: one its callee was asked
    /// to compute.
    fn output(&self, call: usize, output: usize) -> Result<Option<KeyedData>> {
        let Some(outputs) = self.outputs else {
            return Ok(None);
        };
        outputs
            .get(output)
            .ok_or_else(|| {
                read_past_its_outputs(output, outputs.len()).context(format!("reading call {call}"))
            })?
            .clone()
            .with_internal_context(|| {
                format!("call {call} did not compute its output {output}, which a later call reads")
            })
            .map(Some)
    }
}

/// Makes the `index`-th of `calls` once: runs its decided pull, its
/// arguments read through `resolve` - the caller's pins - or from the
/// earlier calls it reads, made first. Its outputs are kept with it, and
/// read from there.
pub(crate) fn make_call<'c>(
    calls: &'c mut [DecidedCall<'_>],
    index: usize,
    executable: &LoadedExecutable,
    mut state: StateAccess<'_>,
    shared: &mut SharedContext<'_>,
    resolve: &dyn Fn(Operand) -> Result<Data>,
) -> Result<MadeCall<'c>> {
    let call = calls
        .get(index)
        .with_internal_context(|| format!("no call {index} was planned"))?;
    if let CallState::Made(_) = &call.state {
        return Ok(MadeCall {
            outputs: calls[index].made_outputs(),
            warnings: Vec::new(),
        });
    }
    // Put back when an earlier call it reads turns out pending: it may be
    // made again.
    let arguments = std::mem::take(&mut calls[index].arguments);
    let mut warnings = Vec::new();
    let mut data = Vec::with_capacity(arguments.len());
    for argument in &arguments {
        data.push(match argument {
            Argument::Pin(from) => resolve(*from)?,
            Argument::Data(argument) => argument.data.clone(),
            Argument::OutputOf { call, output } => {
                let made = make_call(calls, *call, executable, state.reborrow(), shared, resolve)?;
                let read = made.output(*call, *output)?;
                warnings.extend(made.warnings);
                let Some(output) = read else {
                    calls[index].arguments = arguments;
                    return Ok(MadeCall {
                        outputs: None,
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
    let outputs = match pull.run_and_put_back(executable, state, shared)? {
        // What the callee raised covers its outputs' warnings, but for those
        // of an output it kept from an earlier pull.
        Pulled::Ready {
            outputs,
            warnings: raised,
        } => {
            let outputs = (outputs.into_iter())
                .map(|output| {
                    output.map(|output| {
                        warnings.extend(output.warnings);
                        output.data
                    })
                })
                .collect();
            warnings.extend(raised);
            Some(outputs)
        }
        Pulled::Pending => None,
    };
    calls[index].state = CallState::Made(outputs);
    Ok(MadeCall {
        outputs: calls[index].made_outputs(),
        warnings,
    })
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
            outputs: outputs.into_iter().map(Some).collect(),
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
        executable: &'a LoadedExecutable,
        op: OpIndex,
        operation: &'a Operation,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<(OpStatus, Option<Vec<Data>>)> {
        let producers = self.function.analysis.plan_inputs[op.0]
            .iter()
            .filter_map(Operand::op);
        if let Err(error) = self.materialize(executable, producers, state.reborrow(), shared) {
            return Ok((OpStatus::Failed(error), None));
        }
        // A plan input turned out pending as it ran: a call it made waits on
        // a job.
        if let Some(status) = self.status_from_operands(op, state.read(), shared) {
            return Ok((status, None));
        }
        let lends_its_entry =
            self.function.analysis.lends_its_entry[op.0] && self.scope != PullScope::Render;
        let (plan, warnings, plan_lineage) = {
            let mut ctx = PlanContext {
                inputs: self.inputs(shared),
                // The output half of a call at a rate of its own renders:
                // its plans change nothing.
                state: match self.scope {
                    PullScope::Step | PullScope::StepHalf => state.reborrow(),
                    PullScope::Render => StateAccess::Render(state.read()),
                },
                function: &self.function.function,
                seed_identities: &self.function.seed_identities,
                path: &self.path,
                op,
                half: self.function.analysis.half_of(op),
                // A step half pulled as a render changes nothing.
                lends_its_entry,
                executable,
                mode: shared.jobs.mode,
                warnings: Vec::new(),
                lineage: Lineage::default(),
            };
            let plan = operation.plan(&mut ctx);
            (plan, ctx.warnings, ctx.lineage)
        };
        let CallPlan {
            choice,
            planned,
            callee_steps,
        } = match plan {
            Ok(plan) => plan,
            Err(error) => return Ok((OpStatus::Failed(located(operation, error)), None)),
        };
        self.ops[op.0].plan_warnings = warnings;
        if lends_its_entry && let Operation::StateRead(read) = operation {
            self.forget_reads_of_state(read.id);
        }
        if let Err(error) =
            self.run_callee_steps(executable, op, callee_steps, state.reborrow(), shared)
        {
            return Ok((OpStatus::Failed(located(operation, error)), None));
        }
        let (calls, output) = match planned {
            Planned::Outputs(outputs) => {
                self.settle_plan_lineage(op, vec![Some(plan_lineage)]);
                let key = planned_key(op, &self.key_context(shared), choice, &[])?;
                return Ok((OpStatus::Current(key), Some(outputs)));
            }
            Planned::Calls { calls, output } => (calls, output),
        };
        verify_plan(&calls, output)?;
        let output_keys = match self.decide_calls(
            executable,
            op,
            calls,
            output,
            plan_lineage,
            state.reborrow(),
            shared,
        ) {
            Ok(output_keys) => output_keys,
            // A callee's failure, crossing the call as it is decided.
            Err(OpStatus::Failed(error)) => {
                return Ok((OpStatus::Failed(located(operation, error)), None));
            }
            Err(status) => return Ok((status, None)),
        };
        self.ops[op.0].calls.output = output;
        let key = planned_key(op, &self.key_context(shared), choice, &output_keys)?;
        Ok((OpStatus::Current(key), None))
    }

    /// Lets go of what the call's reads of the state `id` returned last, which
    /// a read lending its entry is about to have written in place: the
    /// output half reads it again once the step wrote it, and keeping the
    /// last one would force the write into a copy (`lends_its_entry`).
    fn forget_reads_of_state(&mut self, id: StateId) {
        let reads: Vec<usize> = (self.function.function.code.operations.iter())
            .enumerate()
            .filter(
                |(_, operation)| matches!(operation, Operation::StateRead(read) if read.id == id),
            )
            .map(|(index, _)| index)
            .collect();
        if reads
            .iter()
            .any(|&index| self.memory.root_outputs[index].is_some())
        {
            let memory = Arc::make_mut(&mut self.memory);
            for index in reads {
                memory.root_outputs[index] = None;
            }
        }
    }

    /// Decides each of `calls`, which `op` plans, keeping them with it - the
    /// one at `output` computing only the outputs of `op` read, unless a
    /// later call reads it - and settles `op`'s lineage, `plan_lineage` its
    /// plan's own: the keys of their outputs, or the status `op` takes when
    /// one is pending - what stands in for it - or failed.
    #[expect(
        clippy::too_many_arguments,
        reason = "the op, its plan's calls, output and lineage, and the pull's handles"
    )]
    fn decide_calls(
        &mut self,
        executable: &'a LoadedExecutable,
        op: OpIndex,
        calls: Vec<PlannedCall>,
        output: Option<usize>,
        plan_lineage: Lineage,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> std::result::Result<Vec<Key>, OpStatus> {
        let read_by_a_call: Vec<usize> = calls
            .iter()
            .flat_map(|call| &call.arguments)
            .filter_map(|argument| match argument {
                PlannedArgument::OutputOf { call, .. } => Some(*call),
                PlannedArgument::Pin(_) | PlannedArgument::Data(_) => None,
            })
            .collect();
        let call_count = calls.len();
        let mut decided: Vec<DecidedCall<'a>> = Vec::with_capacity(call_count);
        let mut output_keys = Vec::with_capacity(call_count);
        let mut pending = false;
        let mut failed = None;
        for (index, call) in calls.into_iter().enumerate() {
            let outputs_read = if output == Some(index) && !read_by_a_call.contains(&index) {
                CallOutputsRead::ReadByItsOp
            } else {
                CallOutputsRead::Every
            };
            let call = self.to_decide(op, call, outputs_read).and_then(|call| {
                self.decide_call(executable, op, call, &mut decided, state.reborrow(), shared)
            });
            match call {
                Ok(call) => {
                    match call.output_keys(shared) {
                        DecidedOutputKeys::AllPending => pending = true,
                        DecidedOutputKeys::PerOutput(keys) => {
                            for key in keys {
                                match key {
                                    DecidedOutputKey::Keyed(key) => output_keys.push(key),
                                    DecidedOutputKey::Unread => {
                                        output_keys.push(*UNREAD_OUTPUT_KEY);
                                    }
                                    DecidedOutputKey::Pending => pending = true,
                                    DecidedOutputKey::Failed(error) => {
                                        failed.get_or_insert(error);
                                    }
                                }
                            }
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
        let mut lineage_parts = Vec::with_capacity(call_count + 1);
        lineage_parts.push(Some(plan_lineage));
        lineage_parts.extend(decided.iter().map(|call| call.lineage));
        lineage_parts.resize(call_count + 1, None);
        self.settle_plan_lineage(op, lineage_parts);
        self.ops[op.0].calls.calls = decided;
        if let Some(error) = failed {
            return Err(OpStatus::Failed(error));
        }
        if pending {
            return Err(self.stand_in(op, state.read(), shared, Duration::ZERO));
        }
        Ok(output_keys)
    }

    /// `call`, each pin it passes resolved to what feeds it
    /// (`Planner::argument_pins`), in the scope this pull makes it in,
    /// computing the outputs `outputs_read` says.
    fn to_decide(
        &self,
        op: OpIndex,
        call: PlannedCall,
        outputs_read: CallOutputsRead,
    ) -> Result<CallToDecide> {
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
                    PlannedArgument::OutputOf { call, output } => {
                        Argument::OutputOf { call, output }
                    }
                })
            })
            .collect::<Result<_>>()?;
        Ok(CallToDecide {
            callee: call.callee,
            arguments,
            scope: self.scope.of_call(call.half),
            outputs_read,
        })
    }

    /// Decides `call`, which `op` plans after the `earlier` ones: a pull of
    /// its callee computing the outputs it reads, keyed by its arguments'
    /// keys, given the data of those its callee reads while deciding.
    fn decide_call(
        &mut self,
        executable: &'a LoadedExecutable,
        op: OpIndex,
        call: CallToDecide,
        earlier: &mut [DecidedCall<'a>],
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<DecidedCall<'a>> {
        let pending = |arguments| DecidedCall {
            arguments,
            state: CallState::Made(None),
            lineage: None,
        };
        let CallToDecide {
            callee,
            arguments,
            scope,
            outputs_read,
        } = call;
        let (function_id, path) = self.path.call_at(&self.function.function, op, callee)?;
        let callee = executable.function(function_id)?;
        let mut arguments = arguments;
        give_placement(&mut arguments, &callee.function.code.parameters, &path)?;
        let wanted_outputs =
            WantedOutputs::from_predicate(callee.function.code.outputs.len(), |output| {
                match outputs_read {
                    CallOutputsRead::Every => true,
                    CallOutputsRead::ReadByItsOp => self.reads_output(op, output),
                }
            });
        let Some(keyed) = self.argument_keys(op, &arguments, earlier, shared)? else {
            return Ok(pending(arguments));
        };
        // Its step half is run now, which reads every argument.
        let as_halves = scope == PullScope::Step && callee.analysis.steps_as_halves;
        let slots_read: Vec<usize> = if as_halves {
            (0..arguments.len()).collect()
        } else {
            callee.parameters_read_while_deciding.clone()
        };
        let Some(keyed) = self.with_data_of(
            executable,
            op,
            &arguments,
            &slots_read,
            keyed,
            earlier,
            state.reborrow(),
            shared,
        )?
        else {
            return Ok(pending(arguments));
        };
        let scope = if as_halves {
            let memory = state.call_memory(&path, callee);
            let step_half = CallPull::new(
                callee,
                path.clone(),
                keyed.clone(),
                memory,
                self.store_access,
                PullScope::StepHalf,
                WantedOutputs::none(),
            )
            .decided(executable, state.reborrow(), shared)?
            .run_and_put_back(executable, state.reborrow(), shared)?;
            if let Pulled::Ready { warnings, .. } = step_half {
                self.ops[op.0].plan_warnings.extend(warnings);
            }
            PullScope::Render
        } else {
            scope
        };
        let memory = state.call_memory(&path, callee);
        let pull = CallPull::new(
            callee,
            path,
            keyed,
            memory,
            self.store_access,
            scope,
            wanted_outputs,
        )
        .decided(executable, state, shared)?;
        Ok(DecidedCall {
            arguments,
            lineage: Some(pull.lineage_of_outputs()),
            state: CallState::Decided(Box::new(pull)),
        })
    }

    /// Runs `callee_steps`, the steps of its callee `op` makes before its
    /// calls are decided - its ticks or its substeps - one after the other:
    /// each decided as a pull of its own, then run at once, so the next one
    /// reads the state it wrote (`251-Fixed-Rate Calls.md`).
    // TODO(Runtime) a step of the callee pending is not run again when its
    // step is finished (`Await`): its sinks skipped, it writes no state.
    fn run_callee_steps(
        &mut self,
        executable: &'a LoadedExecutable,
        op: OpIndex,
        callee_steps: Vec<PlannedCall>,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        if callee_steps.is_empty() {
            return Ok(());
        }
        // The steps read their arguments' data: computed first.
        let producers = self.function.analysis.argument_pins[op.0]
            .iter()
            .filter_map(Operand::op);
        self.materialize(executable, producers, state.reborrow(), shared)?;
        for callee_step in callee_steps {
            let outer = state.changeable()?.enter_callee_step();
            let ran = self.run_callee_step(executable, op, callee_step, state.reborrow(), shared);
            state.changeable()?.exit_callee_step(outer);
            ran?;
        }
        Ok(())
    }

    /// Decides `callee_step`, then runs it at once.
    fn run_callee_step(
        &mut self,
        executable: &'a LoadedExecutable,
        op: OpIndex,
        callee_step: PlannedCall,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        // A step half returns nothing: what it computes is its sinks..
        let call = self.to_decide(op, callee_step, CallOutputsRead::Every)?;
        let mut decided =
            [self.decide_call(executable, op, call, &mut [], state.reborrow(), shared)?];
        let made = {
            let inputs = self.inputs(shared);
            make_call(&mut decided, 0, executable, state, shared, &|from| {
                inputs.resolve_data(from)
            })?
        };
        self.ops[op.0].plan_warnings.extend(made.warnings);
        Ok(())
    }

    /// The keys of a call `op` plans with `arguments`, and their lineages,
    /// `None` when one is an `earlier` call's output, pending or failed.
    fn argument_keys(
        &self,
        op: OpIndex,
        arguments: &[Argument],
        earlier: &[DecidedCall<'a>],
        shared: &SharedContext<'_>,
    ) -> Result<Option<Vec<CallArgument>>> {
        let mut keyed = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let (key, lineage) = match argument {
                Argument::Pin(from) => (
                    self.inputs(shared).input_key(*from)?,
                    self.lineage_of(*from),
                ),
                // Made by the plan out of what it read: the op's inputs.
                Argument::Data(data) => (data.key, self.lineage_of_inputs(op)),
                Argument::OutputOf { call, output } => {
                    let read = earlier.get(*call).with_internal_context(|| {
                        format!("call {call} is read before it is planned")
                    })?;
                    let key = match read.output_key(*output, shared) {
                        DecidedOutputKey::Keyed(key) => key,
                        DecidedOutputKey::Unread => {
                            return Err(internal_error!(
                                "call {call} does not compute its output {output}, which a later call reads"
                            ));
                        }
                        DecidedOutputKey::Pending | DecidedOutputKey::Failed(_) => {
                            return Ok(None);
                        }
                    };
                    (key, read.lineage.unwrap_or_default())
                }
            };
            keyed.push(CallArgument {
                key,
                data: None,
                lineage,
            });
        }
        Ok(Some(keyed))
    }

    /// `keyed`, given the data of the `arguments` at `slots`, which its
    /// callee reads while deciding: a pin's producer run ahead, an `earlier`
    /// call made ahead. `None` when one turns out pending.
    #[expect(
        clippy::too_many_arguments,
        reason = "the call, its arguments and the slots read, and the pull's handles"
    )]
    fn with_data_of(
        &mut self,
        executable: &LoadedExecutable,
        op: OpIndex,
        arguments: &[Argument],
        slots: &[usize],
        mut keyed: Vec<CallArgument>,
        earlier: &mut [DecidedCall<'a>],
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<Option<Vec<CallArgument>>> {
        for &slot in slots {
            let argument = arguments
                .get(slot)
                .with_internal_context(|| format!("no argument at slot {slot} is passed"))?;
            let data = match argument {
                Argument::Pin(from) => {
                    if let Some(producer) = from.op() {
                        self.materialize(executable, [producer], state.reborrow(), shared)?;
                        if self.ops[producer.0].status.key().is_none() {
                            return Ok(None);
                        }
                    }
                    self.inputs(shared).resolve_data(*from)?
                }
                Argument::Data(data) => data.data.clone(),
                Argument::OutputOf { call, output } => {
                    let made = {
                        let inputs = self.inputs(shared);
                        make_call(
                            earlier,
                            *call,
                            executable,
                            state.reborrow(),
                            shared,
                            &|from| inputs.resolve_data(from),
                        )?
                    };
                    let read = made.output(*call, *output)?;
                    self.ops[op.0].plan_warnings.extend(made.warnings);
                    let Some(output) = read else {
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
        executable: &LoadedExecutable,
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
                self.run_op(executable, state.reborrow(), OpIndex(index), shared)?;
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
        let steps = self.scope != PullScope::Render;
        let analysis = &self.function.analysis;
        (0..self.ops.len()).any(|index| {
            let sink_to_run = steps
                && analysis.is_root[index]
                && self.function.function.code.operations[index].is_sink()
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

    /// What each of the call's outputs is keyed by, once decided.
    fn decided_output_keys(&self, shared: &SharedContext<'_>) -> Vec<DecidedOutputKey> {
        (0..self.function.function.code.outputs.len())
            .map(|index| self.decided_output_key_at(index, shared))
            .collect()
    }

    /// What the call's output at `index` is keyed by, once decided.
    fn decided_output_key_at(&self, index: usize, shared: &SharedContext<'_>) -> DecidedOutputKey {
        let outputs = &self.function.function.code.outputs;
        match outputs.get(index) {
            None => DecidedOutputKey::Failed(read_past_its_outputs(index, outputs.len())),
            Some(_) if !self.wanted_outputs.contains(index) => DecidedOutputKey::Unread,
            Some(output) => self.decided_output_key(output.from, shared),
        }
    }

    /// What the output returning what `from` holds is keyed by, once
    /// decided.
    fn decided_output_key(&self, from: Operand, shared: &SharedContext<'_>) -> DecidedOutputKey {
        match from {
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
            Operand::Constant(_) | Operand::Parameter(_) | Operand::Stored(_) => {
                match self.inputs(shared).input_key(from) {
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
        executable: &LoadedExecutable,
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
                        executable,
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
            if let PlannedArgument::OutputOf { call: earlier, .. } = argument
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

/// Gives each of a callee's parameters playing `InheritedRole::Placement` the placement of the
/// call at `path`, whatever its caller passes: every caller passes its own, which the call then
/// tells apart from its other placements (`CallPath::placement`).
fn give_placement(
    arguments: &mut [Argument],
    parameters: &BTreeMap<usize, Parameter>,
    path: &CallPath,
) -> Result<()> {
    for (index, parameter) in parameters {
        if parameter.inherited_role() != Some(&InheritedRole::Placement) {
            continue;
        }
        let argument = (arguments.get_mut(*index))
            .with_internal_context(|| format!("the call has no argument {index}"))?;
        *argument = Argument::Data(KeyedData::of_value(Value::Integer(IntegerValue(
            path.placement(),
        ))));
    }
    Ok(())
}
