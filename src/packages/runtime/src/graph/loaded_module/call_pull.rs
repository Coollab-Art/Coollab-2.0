// TODO(Runtime) every per-op table here is a `Vec` indexed by `op.0`, sized to
// the function's operations: an `OpTable<T>` indexed by `OpIndex` would hold
// that invariant in one place, and this `expect` would go.
#![expect(
    clippy::indexing_slicing,
    reason = "a per-op table is sized to its function's operations, and an `OpIndex` is one of them"
)]

use super::loaded_function::{CallsAtLoad, LoadedFunction};
use super::state::{CallMemory, CallPath, PullKind, SimulationState, StateAccess};
use super::{CallScope, LoadedModule, Pulled, PulledOutput};
use crate::counters::Counter;
use crate::gpu::cache_store::KeyAsked;
use crate::gpu::frame_encoder::RunningOp;
use crate::graph::keying::{KeyContext, op_key, planned_key};
use crate::graph::pin_resolver::{CallArgument, kept_outputs};
use crate::graph::plan::{CallPlan, PlanContext, Planned, PlannedArgument, PlannedCall};
use crate::jobs::{JobStatus, ModeKind, Placeholder};
use crate::op_profiler::{OpCallId, OpOutcome, OpSample};
use crate::operations::prelude::OperationKind;
use crate::prelude::*;
use std::collections::HashSet;
use std::time::Duration;
use utils::lock;
use web_time::Instant;

/// One pull of one call: its keys and its transients, which live only as
/// long as the pull. It runs in two passes, in index order. Deciding gives
/// every op its key and its status, which may be a stand-in for a job not
/// done, and asks the store once per key. An op making calls is planned from
/// the data of its plan inputs, which deciding computes ahead, and each call
/// it plans is decided as a pull of its own. Running then runs the ops whose
/// outputs are not at hand (`228-Async Ops as Jobs.md`).
pub(super) struct CallPull<'a> {
    function: &'a LoadedFunction,
    path: CallPath,
    /// What its `GraphInput` sources read: each argument's key, and its data
    /// once the call is made, or deciding reads it.
    arguments: Vec<CallArgument>,
    /// The call's memory: taken from the simulation by a step, which puts
    /// it back after; shared with it by a render, whose first write copies
    /// it.
    memory: Arc<CallMemory>,
    /// This pull's outputs that are not kept past it, held until their last
    /// reader ran. One the plan hands over leaves when that last reader
    /// starts.
    transients: HashMap<OpIndex, TransientOutputs>,
    /// What the pull decided of each op.
    ops: Vec<OpDecision<'a>>,
    store_access: StoreAccess,
    /// Once decided, it has work to do even when the op calling it does not
    /// run: a job to start, or in a step a sink to run - the simulation's
    /// state to write - its own or a call's it decided.
    has_work_of_its_own: bool,
}

/// How a pull asks the store, and what it publishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StoreAccess {
    /// Records the keys it asks for, and publishes what was asked for before
    /// (`CacheStore::get_and_record_ask`).
    Step,
    /// Only looks: what it asks for is its step's, or an export's that nobody
    /// asks for again.
    Render,
    /// Only looks, and publishes every output that may be kept: a module's
    /// warm-up, whose ops' inputs are constants.
    WarmUp,
}

/// What a pull decided of one op.
#[derive(Default)]
pub(crate) struct OpDecision<'a> {
    pub(crate) status: OpStatus,
    /// The key of its own job, which it starts this pull: one not started
    /// yet, or due to be retried.
    job_to_start: Option<Key>,
    /// Its key was asked for in an earlier step: what its output is
    /// published on (`CacheStore::get_and_record_ask`).
    asked_before: bool,
    /// Its outputs under its status's key, as the store held them when
    /// the pull asked it.
    pub(crate) found: Option<Arc<KeyedOutputs>>,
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

/// The calls an op's plan decided.
#[derive(Default)]
pub(crate) struct DecidedCalls<'a> {
    pub(crate) calls: Vec<DecidedCall<'a>>,
    /// The one whose output is the op's (`Planned::Calls::output`).
    pub(crate) output: Option<usize>,
}

impl DecidedCalls<'_> {
    fn have_work(&self) -> bool {
        self.calls.iter().any(DecidedCall::has_work_of_its_own)
    }
}

/// A call an op's plan decided, and what became of it.
pub(crate) struct DecidedCall<'a> {
    arguments: Vec<Argument>,
    state: CallState<'a>,
}

/// An argument of a decided call: a planned one, its pin resolved.
#[derive(Debug, Clone)]
enum Argument {
    Pin(OutputPinRef),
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
    fn has_work_of_its_own(&self) -> bool {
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
    resolve: &dyn Fn(OutputPinRef) -> Result<Data>,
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

/// Puts back, in a step, the memory of the decided `calls` not made: a made
/// call put its own back.
pub(super) fn put_back_calls(calls: Vec<DecidedCall<'_>>, mut state: StateAccess<'_>) {
    for call in calls {
        if let CallState::Decided(pull) = call.state {
            pull.put_back(state.reborrow());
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
    ) -> Self {
        let op_count = function.function.operations.len();
        Self {
            function,
            path,
            arguments,
            memory,
            transients: HashMap::new(),
            ops: std::iter::repeat_with(OpDecision::default)
                .take(op_count)
                .collect(),
            store_access,
            has_work_of_its_own: false,
        }
    }

    /// Puts the call's memory back in the simulation, in a step, with that
    /// of the calls it decided and did not make.
    pub(super) fn put_back(self, mut state: StateAccess<'_>) {
        let Self {
            ops, path, memory, ..
        } = self;
        if let StateAccess::Render(_) = state {
            return;
        }
        for decision in ops {
            put_back_calls(decision.calls.calls, state.reborrow());
        }
        if let StateAccess::Step(state) = state {
            state.put_back_call_memory(path, memory);
        }
    }

    /// Runs a decided pull, and puts its memory back: its output.
    pub(super) fn run_and_put_back(
        mut self,
        module: &LoadedModule,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<Pulled> {
        let ran = self.run(module, state.reborrow(), shared);
        if let Some(op_samples) = shared.op_samples.as_deref_mut() {
            op_samples.samples.extend(self.samples());
        }
        let output = ran.and_then(|()| self.output(shared));
        // Kept even when the pull failed: what ran is still what the call
        // last made.
        self.put_back(state);
        output
    }

    /// Runs the function's ops of constant inputs, into the module's warm-up
    /// frame (`LoadedModule::warm_up`), and its calls when it `makes_calls`.
    /// The calls' memories go to `state`, where a frame finds them; its own
    /// goes, its path not being its own.
    pub(super) fn warm_up(
        mut self,
        module: &'a LoadedModule,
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
        let include: Vec<bool> = warmable
            .iter()
            .zip(&analysis.reachable_in_step)
            .map(|(&warmable, &reachable)| warmable && reachable)
            .collect();
        let warmed = (|| {
            self.decide(module, &include, StateAccess::Step(&mut *state), shared)?;
            let wanted = |op: OpIndex| analysis.publishes[op.0] || analysis.is_root[op.0];
            let needs = self.needs(wanted, true, self.ops.len(), shared);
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
                match self.run_op(module, StateAccess::Step(&mut *state), op, shared) {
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
        for decision in std::mem::take(&mut self.ops) {
            put_back_calls(decision.calls.calls, StateAccess::Step(&mut *state));
        }
        warmed
    }

    /// Decides every op `include` accepts, in index order: an operand is
    /// decided before its consumer.
    pub(super) fn decide(
        &mut self,
        module: &'a LoadedModule,
        include: &[bool],
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let operations = &self.function.function.operations;
        for (index, operation) in operations.iter().enumerate() {
            if include[index] {
                self.decide_op(module, OpIndex(index), operation, state.reborrow(), shared)
                    .with_context(|| {
                        format!("deciding operation \"{}\"", operation.display_label())
                    })?;
            }
        }
        self.has_work_of_its_own = self.find_work_of_its_own();
        Ok(())
    }

    /// `decide`, or on failure the memory put back.
    pub(super) fn decided(
        mut self,
        module: &'a LoadedModule,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<Self> {
        let include = self.function.analysis.reachable(state.pull_kind());
        match self.decide(module, include, state.reborrow(), shared) {
            Ok(()) => Ok(self),
            Err(error) => {
                self.put_back(state);
                Err(error)
            }
        }
    }

    /// Decides `op`'s status and key: what stands in for it when an input is
    /// pending; its job's status when it is a job; and for an op making calls,
    /// its plan and its calls. Then asks the store for it.
    fn decide_op(
        &mut self,
        module: &'a LoadedModule,
        op: OpIndex,
        operation: &'a Operation,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let (status, outputs) = match self.status_from_operands(op, state.read(), shared) {
            Some(status) => (status, None),
            None if operation.makes_calls() => {
                self.plan_op(module, op, operation, state.reborrow(), shared)?
            }
            None => {
                let key = op_key(op, operation, &self.key_context(state.read(), shared))?;
                let status = match operation.runs_as() {
                    RunsAs::Job(_) => self.job_status(op, key, state.read(), shared),
                    RunsAs::Inline(_) => OpStatus::Current(key),
                };
                (status, None)
            }
        };
        self.ops[op.0].status = status;
        self.ask_the_store(op, state.read(), shared);
        if let Some(outputs) = outputs {
            self.keep_planned_outputs(op, outputs, state.read(), shared)?;
        }
        Ok(())
    }

    /// Keeps the `outputs` `op`'s plan gave, as it would had it run: a plan
    /// that resolves the op runs it.
    fn keep_planned_outputs(
        &mut self,
        op: OpIndex,
        outputs: Vec<Data>,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let Some(key) = self.ops[op.0].status.key() else {
            return Ok(());
        };
        if self.has_output(op) {
            return Ok(());
        }
        let outputs = KeyedOutputs {
            key,
            outputs,
            warnings: self.warnings_of(op, Vec::new(), shared)?,
        };
        self.keep_and_publish(op, outputs, state, shared);
        Ok(())
    }

    /// The status of `op`, which makes calls, and its outputs when its plan
    /// gave them: its plan inputs computed, its plan made, and each call it
    /// planned decided. Keyed by what its plan chose and its calls' outputs
    /// (`planned_key`).
    fn plan_op(
        &mut self,
        module: &'a LoadedModule,
        op: OpIndex,
        operation: &'a Operation,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<(OpStatus, Option<Vec<Data>>)> {
        let producers = self.function.analysis.plan_inputs[op.0]
            .iter()
            .filter_map(OutputPinRef::op);
        if let Err(error) = self.materialize(module, producers, state.reborrow(), shared) {
            return Ok((OpStatus::Failed(error), None));
        }
        // A plan input turned out pending as it ran: a call it made waits on
        // a job.
        if let Some(status) = self.status_from_operands(op, state.read(), shared) {
            return Ok((status, None));
        }
        let (plan, warnings) = {
            let mut ctx = PlanContext {
                inputs: self.inputs(shared),
                state: state.reborrow(),
                function: &self.function.function,
                path: &self.path,
                op,
                warnings: Vec::new(),
            };
            let plan = operation.plan(&mut ctx);
            (plan, ctx.warnings)
        };
        let CallPlan { choice, planned } = match plan {
            Ok(plan) => plan,
            Err(error) => return Ok((OpStatus::Failed(error), None)),
        };
        self.ops[op.0].plan_warnings = warnings;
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
            let call = self
                .with_pins_resolved(op, call)
                .and_then(|(slot, arguments)| {
                    self.decide_call(
                        module,
                        op,
                        slot,
                        arguments,
                        &mut decided,
                        state.reborrow(),
                        shared,
                    )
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

    /// `call`'s slot and its arguments, each pin it passes resolved to what
    /// feeds it (`Planner::argument_pins`).
    fn with_pins_resolved(&self, op: OpIndex, call: PlannedCall) -> Result<(usize, Vec<Argument>)> {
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
        Ok((call.slot, arguments))
    }

    /// Decides the call to `slot` with `arguments`, which `op` plans after
    /// the `earlier` ones: a pull of its callee, keyed by its arguments'
    /// keys, given the data of those its callee reads while deciding.
    #[expect(
        clippy::too_many_arguments,
        reason = "the call, the calls before it, and the pull's handles"
    )]
    fn decide_call(
        &mut self,
        module: &'a LoadedModule,
        op: OpIndex,
        slot: usize,
        arguments: Vec<Argument>,
        earlier: &mut [DecidedCall<'a>],
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<DecidedCall<'a>> {
        let pending = |arguments| DecidedCall {
            arguments,
            state: CallState::Made(None),
        };
        let (callee, path) = self.path.call_at(&self.function.function, op, slot)?;
        let callee = module.function(callee)?;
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
        let pull = CallPull::new(callee, path, keyed, memory, self.store_access)
            .decided(module, state, shared)?;
        Ok(DecidedCall {
            arguments,
            state: CallState::Decided(Box::new(pull)),
        })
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
        for &slot in &callee.arguments_read_while_deciding {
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
    fn materialize(
        &mut self,
        module: &LoadedModule,
        producers: impl IntoIterator<Item = OpIndex>,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let wanted: Vec<OpIndex> = producers
            .into_iter()
            .filter(|&producer| {
                self.ops[producer.0].status.key().is_some() && !self.has_output(producer)
            })
            .collect();
        let Some(last) = wanted.iter().map(|op| op.0).max() else {
            return Ok(());
        };
        let needs = self.needs(|op| wanted.contains(&op), false, last + 1, shared);
        for (index, need) in needs.into_iter().enumerate() {
            if need == Need::Runs {
                self.run_op(module, state.reborrow(), OpIndex(index), shared)?;
            }
        }
        Ok(())
    }

    /// `CallPull::has_work_of_its_own`, once every op is decided.
    fn find_work_of_its_own(&self) -> bool {
        let steps = self.store_access != StoreAccess::Render;
        let analysis = &self.function.analysis;
        self.ops.iter().enumerate().any(|(index, decision)| {
            let sink_to_run = steps
                && analysis.is_root[index]
                && self.function.function.operations[index].is_sink()
                && match &decision.status {
                    OpStatus::Failed(_) => true,
                    OpStatus::Current(_) => !self.has_output(OpIndex(index)),
                    OpStatus::Unkeyed
                    | OpStatus::Previous(_)
                    | OpStatus::Placeholder(_)
                    | OpStatus::Pending => false,
                };
            sink_to_run || decision.job_to_start.is_some() || decision.calls.have_work()
        })
    }

    /// What the call's output is keyed by, once decided.
    fn decided_output_key(&self, shared: &SharedContext<'_>) -> DecidedOutputKey {
        let Some(output) = self.function.function.output_pin() else {
            return DecidedOutputKey::Failed(internal_error!("a called function has no output"));
        };
        match output {
            OutputPinRef::Operation { op, output } => {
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
            OutputPinRef::Source(_) => match self.inputs(shared).input_key(output) {
                Ok(key) => DecidedOutputKey::Keyed(key),
                Err(error) => DecidedOutputKey::Failed(error),
            },
        }
    }

    /// A step pulls the output and the sinks; a render, the output alone.
    /// Runs what is to run of the decided pull, and the calls with work of
    /// their own of an op that does not run.
    pub(super) fn run(
        &mut self,
        module: &LoadedModule,
        mut state: StateAccess<'_>,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let function = self.function;
        let analysis = &function.analysis;
        let operations = &function.function.operations;
        let pull = state.pull_kind();
        let wanted = |op: OpIndex| {
            analysis.is_root[op.0] && (pull == PullKind::Step || !operations[op.0].is_sink())
        };
        let needs = self.needs(wanted, true, self.ops.len(), shared);
        for (decision, need) in self.ops.iter_mut().zip(needs) {
            decision.need = need;
        }
        let result = (|| {
            for index in 0..self.ops.len() {
                let op = OpIndex(index);
                if self.ops[index].need == Need::Runs {
                    self.run_op(module, state.reborrow(), op, shared)?;
                } else if self.ops[index].calls.have_work() {
                    self.make_calls_with_work(module, state.reborrow(), op, shared)?;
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

    /// Makes the calls of `op` with work of their own, `op` itself not
    /// running: its output stays as it is, and their jobs start, their
    /// sinks run.
    fn make_calls_with_work(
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

    /// Runs `op` as its status says, and drops what only it read.
    fn run_op(
        &mut self,
        module: &LoadedModule,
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
            self.run_ready_op(module, state, op, shared)?;
        }
        let analysis = &self.function.analysis;
        for operand in &analysis.operands[op.0] {
            if analysis.last_reader[operand.0] == Some(op) {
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
        if let Some(job_key) = self.ops[op.0].job_to_start.take() {
            self.start_job(module, state.reborrow(), op, job_key, shared)?;
        }
        match &self.ops[op.0].status {
            OpStatus::Current(key) => {
                let key = *key;
                self.execute_op(module, state, op, key, shared)
            }
            OpStatus::Placeholder(placeholder) => {
                let outputs = KeyedOutputs {
                    key: placeholder.key(),
                    outputs: placeholder.outputs(),
                    warnings: Vec::new(),
                };
                self.keep_and_publish(op, outputs, state.read(), shared);
                Ok(())
            }
            OpStatus::Failed(error) => Err(error.clone().context(failure_context(operation))),
            OpStatus::Unkeyed | OpStatus::Previous(_) | OpStatus::Pending => Ok(()),
        }
    }

    /// Keeps `op`'s outputs for the rest of the pull, and publishes them when
    /// they may be kept and are to be published as they are made: when
    /// asked for before; a placeholder; a job's, slow to make, and what
    /// stands in for the op while its next job runs; one read while
    /// deciding; or a warm-up's.
    fn keep_and_publish(
        &mut self,
        op: OpIndex,
        outputs: KeyedOutputs,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) {
        let decision = &self.ops[op.0];
        let publishes_when_made = decision.asked_before
            || matches!(decision.status, OpStatus::Placeholder(_))
            || self.function.function.operations[op.0].is_job()
            || self.function.analysis.read_while_deciding[op.0]
            || self.store_access == StoreAccess::WarmUp;
        if let Some(outputs) = self.keep(op, Arc::new(outputs))
            && publishes_when_made
        {
            state.publish(shared.frame, outputs, self.function.retention_of(op));
        }
    }

    /// Whether an operand of `op` is pending.
    fn reads_pending_operand(&self, op: OpIndex) -> bool {
        self.function.analysis.operands[op.0]
            .iter()
            .any(|operand| matches!(self.ops[operand.0].status, OpStatus::Pending))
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
        self.reads_pending_operand(op)
            .then(|| self.stand_in(op, state, shared))
    }

    /// The error of `op`'s first operand that failed.
    fn failed_operand(&self, op: OpIndex) -> Option<Error> {
        self.function.analysis.operands[op.0]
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
    /// otherwise. Marks the pull's jobs loading when something stands in.
    fn stand_in(
        &mut self,
        op: OpIndex,
        state: &SimulationState,
        shared: &SharedContext<'_>,
    ) -> OpStatus {
        if shared.jobs.mode == ModeKind::Await {
            return OpStatus::Pending;
        }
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
    /// written only when it moved, so a render reading the step's memory
    /// copies it only then.
    fn remember_key(&mut self, op: OpIndex, key: Key) {
        if self.memory.last_keys[op.0] != Some(key) {
            Arc::make_mut(&mut self.memory).last_keys[op.0] = Some(key);
        }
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
        let (Some(key), true) = (self.ops[index].status.key(), self.publishes(op)) else {
            return;
        };
        // What this simulation uses stays in the store, read this pull or
        // not: an op upstream of a hit is never asked for.
        let (published, asked_before) = match self.store_access {
            StoreAccess::Step => {
                let (published, asked) = state.find_and_record_ask_in(shared.store, key);
                (published, asked == KeyAsked::Again)
            }
            StoreAccess::Render | StoreAccess::WarmUp => (state.find_in(shared.store, key), false),
        };
        self.ops[index].asked_before = asked_before;
        if let Some(published) = &published {
            self.ops[index].found = Some(published.clone());
            if matches!(self.ops[index].status, OpStatus::Current(_)) {
                self.remember_key(op, key);
            }
        }
        if self.function.analysis.is_root[index] {
            match published {
                Some(published) => self.adopt_published_root(op, published),
                None if asked_before => self.publish_own_root(op, key, state, shared),
                None => {}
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
            Arc::make_mut(&mut self.memory).root_outputs[root.0] = Some(published);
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
    fn needs(
        &self,
        wanted: impl Fn(OpIndex) -> bool,
        jobs: bool,
        until: usize,
        shared: &SharedContext<'_>,
    ) -> Vec<Need> {
        let mut needs = vec![Need::NotNeeded; until];
        let need = |need: &mut Need| {
            if *need == Need::NotNeeded {
                *need = Need::Needed;
            }
        };
        for index in (0..until).rev() {
            let op = OpIndex(index);
            let decision = &self.ops[index];
            if jobs && decision.job_to_start.is_some() {
                needs[index] = Need::Runs;
            }
            let is_missing = match &decision.status {
                OpStatus::Failed(_) => true,
                OpStatus::Unkeyed | OpStatus::Pending => false,
                OpStatus::Current(_) | OpStatus::Previous(_) | OpStatus::Placeholder(_) => {
                    !self.has_output(op)
                }
            };
            if wanted(op) {
                if is_missing {
                    needs[index] = Need::Runs;
                } else {
                    need(&mut needs[index]);
                }
            }
            let runs = needs[index] == Need::Runs && self.reads_operands(op, shared);
            let makes_calls_with_work =
                jobs && needs[index] != Need::Runs && decision.calls.have_work();
            if !runs && !makes_calls_with_work {
                continue;
            }
            for &operand in &self.function.analysis.operands[index] {
                if self.ops[operand.0].status.key().is_some() && !self.has_output(operand) {
                    needs[operand.0] = Need::Runs;
                } else {
                    need(&mut needs[operand.0]);
                }
            }
        }
        needs
    }

    /// What became of each op of this pull, for a profiled pull: once
    /// [`Self::run`] ran.
    pub(super) fn samples(&self) -> impl Iterator<Item = OpSample> + '_ {
        let path_placed_by = self.path.outermost_placed_by();
        self.ops
            .iter()
            .zip(&self.function.function.operations)
            .enumerate()
            .map(move |(index, (decision, operation))| OpSample {
                id: self.op_call_id(OpIndex(index)),
                kind: OperationKind::from(operation),
                outcome: decision.outcome(),
                placed_by: path_placed_by.or(match operation {
                    Operation::Call(OpCall { placed_by, .. }) => *placed_by,
                    _ => None,
                }),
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
    /// lookup an op reading it makes, `PinResolver`).
    fn has_output(&self, op: OpIndex) -> bool {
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

    /// What the pull's ops read, the variables and render size `shared` has.
    fn inputs<'b, 's: 'b>(&'b self, shared: &SharedContext<'s>) -> PinResolver<'b> {
        PinResolver {
            transients: &self.transients,
            root_outputs: &self.memory.root_outputs,
            ops: &self.ops,
            sources: &self.function.function.sources,
            constant_keys: &self.function.constant_keys,
            arguments: &self.arguments,
            variables: shared.variables,
            render_size: shared.render_size,
        }
    }

    fn key_context<'b, 's: 'b>(
        &'b self,
        state: &'b SimulationState,
        shared: &SharedContext<'s>,
    ) -> KeyContext<'b> {
        KeyContext {
            inputs: self.inputs(shared),
            config_keys: &self.function.config_keys,
            input_pins: &self.function.analysis.input_pins,
            state,
            audio_capture: shared.audio_capture,
            files_root: shared.files_root,
        }
    }

    /// Runs `op`, whose status is current, and keeps its outputs under
    /// `key`, with what degrades them, publishing them when they are to be.
    /// An op calling a function that turns out pending is pending too, and
    /// keeps nothing.
    fn execute_op(
        &mut self,
        module: &LoadedModule,
        mut state: StateAccess<'_>,
        op: OpIndex,
        key: Key,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let operation = &self.function.function.operations[op.0];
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
        let Some((outputs, warnings)) = ran? else {
            return Ok(());
        };
        let warnings = self.warnings_of(op, warnings, shared)?;
        lock(&state.read().executed).push((self.path.clone(), op));
        shared.store.counters().add(Counter::OpsExecuted, 1);
        self.ops[op.0].executed = true;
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

    /// What degrades `op`'s outputs: its `own` warnings, its plan's and its
    /// operands', each once.
    fn warnings_of(
        &self,
        op: OpIndex,
        mut own: Vec<Error>,
        shared: &SharedContext<'_>,
    ) -> Result<Vec<Error>> {
        own.extend(self.ops[op.0].plan_warnings.iter().cloned());
        // A job's result, taken in a later pull than its start, reads no
        // operand: they need not be at hand.
        // TODO(Runtime) Carry what degrades a job's operands with the job, so
        // its result says it too.
        let inputs = self.inputs(shared);
        for &operand in &self.function.analysis.operands[op.0] {
            if self.has_output(operand) {
                own.extend(inputs.operation_warnings(operand)?);
            }
        }
        Ok(deduplicated(own))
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
                    ExecuteOutcome::Ready(outputs) => Ok(Some((outputs, warnings))),
                    ExecuteOutcome::Pending => {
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
    /// gave. The context holds the calls the op's plan decided; those it did
    /// not make are put back.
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
        let calls = std::mem::take(&mut self.ops[op.0].calls);
        let inputs = self.inputs(shared);
        let scope = CallScope {
            module,
            function: &self.function.function,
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
            Arc::make_mut(&mut self.memory).root_outputs[op.0] = Some(outputs.clone());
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

    /// The operands' outputs the analysis hands over to `reader`, out of the
    /// transients: each is read by one of its pins alone, and by no op after
    /// it.
    fn hand_over_operands(&mut self, reader: OpIndex) -> Vec<((OpIndex, usize), Option<Data>)> {
        self.function.analysis.handed_over_to[reader.0]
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

/// What an error of `operation` says it was doing.
fn failure_context(operation: &Operation) -> String {
    format!("Operation \"{}\" failed", operation.display_label())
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
