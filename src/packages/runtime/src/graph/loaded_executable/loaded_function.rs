// TODO(Runtime) see `call_pull.rs`: an `OpTable<T>` indexed by `OpIndex`.
#![expect(
    clippy::indexing_slicing,
    reason = "a per-op table is sized to its function's operations, and an `OpIndex` is one of them"
)]

use super::call_pull::{PullScope, warmable_ops};
use super::state::CallMemory;
use crate::ValueKey;
use crate::graph::keying::{ExternalLeaf, Leaf};
use crate::operations::DataFunctionId;
use crate::prelude::*;
use slots::prelude::{IntegerValue, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Mutex;
use utils::lock;

#[derive(Debug)]
pub(super) struct LoadedFunction {
    pub(super) id: DataFunctionId,
    pub(super) function: Arc<DataFunction>,
    /// Each op's kind and configuration key
    /// (`Operation::kind_and_configuration_key`), computed once.
    pub(super) kind_and_configuration_keys: Vec<Key>,
    /// Each of `DataFunction::constants`' key, computed once.
    pub(super) constant_keys: Vec<Key>,
    /// What it computes, by content: never where a call sits (`content_key`).
    pub(super) content_key: Key,
    pub(crate) seed_identities: SeedIdentities,
    pub(super) analysis: FunctionAnalysis,
    /// What the function reads from outside its arguments - stored values, the
    /// render size, files - its callees' included.
    pub(super) leaves: Vec<ExternalLeaf>,
    /// The arguments a step of it reads: with `leaves`, all a pull of it
    /// depends on, what keeps a call still (`244-Keys Kept Across Pulls.md`).
    pub(super) parameters_read: Vec<usize>,
    /// By op, what it reads from outside itself directly - its own
    /// `ExternalLeaf`, what its pins read from outside the function, not its operands' - as
    /// indices into `leaves` followed by `parameters_read`: an op none of
    /// which moved, its operands under the keys they had, keeps its key
    /// (`CallPull::kept_key`).
    pub(super) direct_leaves: Vec<Vec<usize>>,
    /// The arguments whose data a pull of the function reads while it decides
    /// its ops, before it runs any (`CallPull::decide`): those feeding an
    /// op's plan, or what an op passes to a callee reading its own while
    /// deciding - every argument of one stepping its callee while it is
    /// decided (`pins_read_while_deciding`). Its caller gives it their data
    /// along with their keys.
    pub(super) parameters_read_while_deciding: Vec<usize>,
    /// A call of it can run in an executable's warm-up: every op a step of it
    /// may run is warmable, and it reads nothing a frame provides.
    pub(super) runs_at_load: bool,
    /// By op, how long the store keeps its outputs: `Compiled` for one making
    /// device objects (`Operation::makes_device_objects`), `WhileBudgetAllows`
    /// for one the warm-up could run, every call made (`warmable_ops`) - its
    /// outputs never change.
    retentions: Vec<Retention>,
}

impl LoadedFunction {
    #[expect(clippy::indexing_slicing, reason = "a per-op table, sized at load")]
    pub(super) fn retention_of(&self, op: OpIndex) -> Retention {
        self.retentions[op.0]
    }

    /// Every one of its outputs: what its driver reads of the entry.
    pub(super) fn all_outputs(&self) -> WantedOutputs {
        WantedOutputs::all(self.function.code.outputs.len())
    }

    /// The memory of a call of the function that kept nothing yet.
    pub(super) fn fresh_memory(&self) -> CallMemory {
        CallMemory::new(self.function.code.operations.len())
    }
}

/// Which of a function's outputs a pull of it computes, by index: those its
/// caller reads, every one at the entry, which its driver reads. The ops only
/// an output not wanted reaches are not decided. One bit per output, of at
/// most [`Self::MAX`] outputs (`Self::verify_count`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct WantedOutputs(u64);

impl WantedOutputs {
    /// The most outputs a function may have.
    const MAX: usize = u64::BITS as usize;

    /// Each of a function's `count` outputs.
    pub(super) fn all(count: usize) -> Self {
        Self::from_predicate(count, |_| true)
    }

    /// Of a function's `count` outputs, those `is_wanted` accepts.
    pub(super) fn from_predicate(count: usize, is_wanted: impl Fn(usize) -> bool) -> Self {
        Self(
            (0..count.min(Self::MAX))
                .filter(|&output| is_wanted(output))
                .fold(0, |bits, output| bits | 1 << output),
        )
    }

    pub(super) fn none() -> Self {
        Self(0)
    }

    pub(super) fn contains(self, output: usize) -> bool {
        output < Self::MAX && self.0 & 1 << output != 0
    }

    /// Each output `other` wants, it wants too.
    pub(super) fn covers(self, other: WantedOutputs) -> bool {
        other.0 & !self.0 == 0
    }

    fn indices(self) -> impl Iterator<Item = usize> {
        (0..Self::MAX).filter(move |&output| self.contains(output))
    }

    /// A function of `count` outputs fits a set of them: our bug otherwise,
    /// as only our code builds functions.
    fn verify_count(count: usize) -> Result<()> {
        if count > Self::MAX {
            return Err(internal_error!(
                "a function has {count} outputs, more than the {} a call chooses among",
                Self::MAX
            ));
        }
        Ok(())
    }
}

/// What a pull in one scope, computing some of the function's outputs, runs
/// of it: computed once per scope and set of outputs
/// (`FunctionAnalysis::masks`).
#[derive(Debug)]
pub(super) struct PullMasks {
    /// By op, whether the pull decides it: those its scope reaches from
    /// what it wants.
    pub(super) decided: Box<[bool]>,
    /// By op, whether it is a root the pull wants: a step wants the sinks
    /// and the ops of the wanted outputs, a step half the sinks alone, a
    /// render those outputs' ops alone.
    pub(super) wanted_roots: Box<[bool]>,
}

/// What `PullMasks` are derived from, past the step half.
#[derive(Debug)]
struct OutputReach {
    /// By output, the ops it depends on.
    reachable_by_output: Vec<Vec<bool>>,
    /// By output, the op it returns an output of.
    output_ops: Vec<Option<OpIndex>>,
    /// By op, whether it is a sink.
    sinks: Vec<bool>,
}

impl OutputReach {
    fn masks(
        &self,
        scope: PullScope,
        wanted: WantedOutputs,
        reachable_in_step_half: &[bool],
    ) -> PullMasks {
        let (mut decided, mut wanted_roots) = match scope {
            PullScope::Step | PullScope::StepHalf => {
                (reachable_in_step_half.to_vec(), self.sinks.clone())
            }
            PullScope::Render => (vec![false; self.sinks.len()], vec![false; self.sinks.len()]),
        };
        // A step half returns nothing.
        if scope != PullScope::StepHalf {
            for output in wanted.indices() {
                if let Some(reachable) = self.reachable_by_output.get(output) {
                    for (decides, &by_output) in decided.iter_mut().zip(reachable) {
                        *decides |= by_output;
                    }
                }
                if let Some(Some(op)) = self.output_ops.get(output) {
                    wanted_roots[op.0] = true;
                }
            }
        }
        PullMasks {
            decided: decided.into(),
            wanted_roots: wanted_roots.into(),
        }
    }
}

/// Who reads an op's output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OutputReader {
    /// One of the function's ops, through one of its pins.
    Op(OpIndex),
    /// The function itself: the output at this index returns it.
    DataFunctionOutput(usize),
}

/// Whether the functions an op calls can run in an executable's warm-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CallsAtLoad {
    NoCall,
    CanRun,
    NeedAFrame,
}

/// What `LoadedExecutable::load` derives from a function, so a pull only
/// reads it: which ops a pull may run, which outputs may outlive it, what its
/// ops read. The runtime computes it rather than trusting the executable.
#[derive(Debug)]
pub(super) struct FunctionAnalysis {
    /// The step half or the output half: what a whole step may run.
    pub(super) reachable_in_step: Vec<bool>,
    /// The step half: what feeds a sink, an op whose plan changes the state
    /// (a switcher's selection, the steps of the callee of a call at a rate
    /// of its own), or a call of a function with a step half of its own -
    /// what a tick or a substep runs (`CallHalf::StepHalf`,
    /// `251-Fixed-Rate Calls.md`).
    pub(super) reachable_in_step_half: Vec<bool>,
    /// Its step half runs something: stepping it is no empty work.
    pub(super) has_step_half: bool,
    /// Its output half may read a state 0 steps ago, what its step writes: a
    /// whole step of it is its step half run, then its output half decided
    /// (`steps_as_halves`).
    pub(super) steps_as_halves: bool,
    output_reach: OutputReach,
    /// The masks of a pull computing every output, by scope
    /// (`scope_index`): most pulls'.
    every_output_masks: [Arc<PullMasks>; 3],
    /// The masks of the pulls computing fewer, as they come: a render of
    /// some outputs runs what they depend on alone.
    partial_masks: Mutex<HashMap<(PullScope, WantedOutputs), Arc<PullMasks>>>,
    /// An output's op, or a sink.
    pub(super) is_root: Vec<bool>,
    /// By op, each of its outputs read and by whom: `(output, reader)`.
    pub(super) output_readers: Vec<Vec<(usize, OutputReader)>>,
    /// The ops `is_root` says are, in index order.
    pub(super) roots: Vec<OpIndex>,
    /// The op's output may be kept in the store (`publishing_ops`): never a
    /// sink's, nor a call's, which its callee keeps (`219-Cache Store.md`).
    /// One that may be is never handed over to its reader: the store may
    /// hold it.
    pub(super) publishes: Vec<bool>,
    /// The op's outputs, when they may be kept (`publishes`), are published as
    /// soon as they are made, in any pull, whether or not their key was asked
    /// for before: a job's, slow to make again, and what stands in for the op
    /// while its next job runs is found there; one feeding a pin whose data the
    /// pull reads while it decides another op (`pins_read_while_deciding`), so
    /// the next pull finds it rather than run it again just to decide; and
    /// device objects (`219-Cache Store.md`). A pull adds its own reasons
    /// (`CallPull::keep_and_publish`).
    pub(super) publishes_when_made: Vec<bool>,
    /// What feeds each op's input pins, in order (`Operation::inputs`).
    pub(super) input_pins: Vec<Vec<Operand>>,
    /// Each op's distinct operands (`Operation::input_operations`).
    pub(super) operands: Vec<Vec<OpIndex>>,
    /// The op reads a file, or is downstream of one that does: its result
    /// can fail for a reason that comes and goes - a missing file, in a
    /// scene not shown - so a warm-up failure is left for the frame that
    /// needs it.
    pub(super) reads_files: Vec<bool>,
    pub(super) calls_at_load: Vec<CallsAtLoad>,
    /// The input pins whose data each op's plan reads (`Operation::plan_inputs`).
    pub(super) plan_inputs: Vec<Vec<Operand>>,
    /// The pins each op passes to its calls (`Planner::argument_pins`).
    pub(super) argument_pins: Vec<Vec<Operand>>,
    /// The op is a state read handing its entry to the state's write
    /// (`entry_lending_reads`).
    pub(super) lends_its_entry: Vec<bool>,
    /// Each lending read's chain to its state's write (`lending_chains`).
    pub(super) lending_chains: Vec<LendingChain>,
    /// The op is in a lending chain, between its read and its write: never
    /// published, so never found in the store.
    pub(super) between_lent_entry_and_write: Vec<bool>,
}

/// The ops on a path from a read lending its entry (`entry_lending_reads`) to
/// its state's write: what a step makes of the lent entry - its buffer grown,
/// then written by one pass after the other - each handed over to the next,
/// so each writes it in place. Kept in the store, an output would be a second
/// holder, and its reader would write a copy every step, for a key that moves
/// with the state's every step anyway. A pull runs the ops of a chain only
/// when its write lands (`276-State Entry Lending.md`).
#[derive(Debug)]
pub(super) struct LendingChain {
    pub(super) write: OpIndex,
    /// Between the read and the write, both left out, in index order.
    pub(super) between: Vec<OpIndex>,
}

impl LoadedFunction {
    /// `function` planned, against each function it calls, loaded.
    pub(super) fn new<'a>(
        id: DataFunctionId,
        function: Arc<DataFunction>,
        callee: impl Fn(DataFunctionId) -> Result<&'a LoadedFunction>,
    ) -> Result<Self> {
        verify_operand_order(&function)?;
        WantedOutputs::verify_count(function.code.outputs.len())?;
        for operation in &function.code.operations {
            operation.verify_supported()?;
            if let Some(placeholder) = operation.placeholder_while_pending() {
                placeholder.build_ahead();
            }
        }
        let kind_and_configuration_keys: Vec<Key> = function
            .code
            .operations
            .iter()
            .map(Operation::kind_and_configuration_key)
            .collect();
        let constant_keys: Vec<Key> = function.code.constants.iter().map(Key::of).collect();
        // The functions each op calls.
        let callees = function
            .code
            .operations
            .iter()
            .map(|operation| {
                let ids = operation.callees(&function.code)?.into_functions();
                ids.into_iter().map(&callee).collect::<Result<Vec<_>>>()
            })
            .collect::<Result<Vec<_>>>()?;
        let content_key = content_key(
            &function,
            &kind_and_configuration_keys,
            &constant_keys,
            &callees,
            &callee,
        )?;
        let seed_identities = seed_identities(&function, &callee)?;
        let (analysis, op_leaves, pins_read_while_deciding) =
            FunctionAnalysis::new(&function, &callees);
        let (leaves, parameters_read) =
            function_leaves(&function, &analysis.reachable_in_step, &op_leaves);
        let parameters_read_while_deciding = parameters_read_while_deciding(
            &function,
            &analysis,
            &pins_read_while_deciding,
            &op_leaves,
        );
        // What its callees read is in its leaves already.
        let runs_at_load = !leaves.iter().any(ExternalLeaf::is_provided_by_a_frame)
            && function
                .code
                .operations
                .iter()
                .enumerate()
                .filter(|(index, _)| analysis.reachable_in_step[*index])
                .all(|(index, operation)| {
                    operation.is_warmable()
                        && analysis.calls_at_load[index] != CallsAtLoad::NeedAFrame
                });
        let retentions = warmable_ops(&function, &analysis.calls_at_load, true)
            .into_iter()
            .zip(&function.code.operations)
            .map(|(is_constant, operation)| {
                if operation.makes_device_objects() {
                    Retention::Compiled
                } else if is_constant {
                    Retention::WhileBudgetAllows
                } else {
                    Retention::UntilIdle
                }
            })
            .collect();
        Ok(Self {
            id,
            analysis,
            direct_leaves: direct_leaves(&function, &leaves, &parameters_read),
            leaves,
            parameters_read,
            parameters_read_while_deciding,
            runs_at_load,
            retentions,
            function,
            kind_and_configuration_keys,
            constant_keys,
            content_key,
            seed_identities,
        })
    }
}

/// What `function` computes, by content: each op's kind and configuration,
/// what feeds its pins and the content of the functions it calls, then its
/// constants, parameters, stored reads by key, outputs and states, their
/// seeds by content. Never where a call sits (`OpCall::call_site`) nor what
/// a stored read declares beside its key, which a function's id holds: a
/// recompile that only moves a UiNode seeds no state again
/// (`275-State Seeds.md`). A parameter's name is no label: an entry
/// function's parameter reads the root's input it names.
fn content_key<'a>(
    function: &DataFunction,
    kind_and_configuration_keys: &[Key],
    constant_keys: &[Key],
    callees: &[Vec<&LoadedFunction>],
    callee: &impl Fn(DataFunctionId) -> Result<&'a LoadedFunction>,
) -> Result<Key> {
    let operations: Vec<(Key, Vec<Operand>, Vec<Key>)> = (function.code.operations.iter())
        .zip(kind_and_configuration_keys)
        .zip(callees)
        .map(|((operation, key), callees)| {
            let callees = callees.iter().map(|callee| callee.content_key).collect();
            (*key, operation.inputs(), callees)
        })
        .collect();
    let stored_reads: Vec<&ValueKey> = (function.code.stored_reads.iter())
        .map(|read| &read.key)
        .collect();
    let states = (function.code.states.iter())
        .map(|(id, state)| {
            let seed = callee(state.seed)?.content_key;
            Ok((
                *id,
                &state.data_type,
                state.history_depth,
                seed,
                &state.seeded_together_with,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Key::of(&(
        operations,
        constant_keys,
        &function.code.parameters,
        stored_reads,
        &function.code.outputs,
        states,
    )))
}

/// `LoadedFunction::seed_identities` of `function`.
fn seed_identities<'a>(
    function: &DataFunction,
    callee: &impl Fn(DataFunctionId) -> Result<&'a LoadedFunction>,
) -> Result<SeedIdentities> {
    let seed_content =
        |id: &StateId| -> Result<Key> { Ok(callee(function.code.state(*id)?.seed)?.content_key) };
    (function.code.states.iter())
        .map(|(id, state)| {
            let mut together: Vec<StateId> = state.seeded_together_with.clone();
            together.push(*id);
            together.sort();
            together.dedup();
            let contents = together
                .iter()
                .map(seed_content)
                .collect::<Result<Vec<Key>>>()?;
            Ok((*id, Key::of(&contents)))
        })
        .collect::<Result<BTreeMap<_, _>>>()
        .map(SeedIdentities)
}

// What the functions each op calls read from outside their arguments.
fn callee_leaves(callees: &[Vec<&LoadedFunction>]) -> Vec<Vec<ExternalLeaf>> {
    callees
        .iter()
        .map(|callees| {
            let mut from_callees: Vec<ExternalLeaf> = Vec::new();
            for callee in callees {
                for leaf in &callee.leaves {
                    if !from_callees.contains(leaf) {
                        from_callees.push(leaf.clone());
                    }
                }
            }
            from_callees
        })
        .collect()
}

/// `LoadedFunction::parameters_read_while_deciding`: those any pin read while
/// deciding an op a step may decide comes from.
fn parameters_read_while_deciding(
    function: &DataFunction,
    analysis: &FunctionAnalysis,
    pins_read_while_deciding: &[Vec<Operand>],
    op_leaves: &[HashSet<Leaf>],
) -> Vec<usize> {
    let mut read = BTreeSet::new();
    for (index, pins) in pins_read_while_deciding.iter().enumerate() {
        if !analysis.reachable_in_step[index] {
            continue;
        }
        for pin in pins {
            read.extend(
                pin_leaves(function, op_leaves, *pin).filter_map(|leaf| match leaf {
                    Leaf::Parameter(slot) => Some(slot),
                    Leaf::External(_) => None,
                }),
            );
        }
    }
    read.into_iter().collect()
}

/// The pins whose data deciding `operation` reads: its plan inputs, what it
/// passes at the argument slots its callees read while deciding - all its
/// pins when one of those is data it makes, or an earlier call's output, and
/// when its callee's steps or a callee's step half run while it is decided
/// (`decide_call`), reading every argument - the path whose file's version
/// keys it, and every pin of an op keyed by what it gives, which runs while
/// it is decided.
fn pins_read_while_deciding(
    operation: &Operation,
    plan_inputs: &[Operand],
    argument_pins: &[Operand],
    callees: &[&LoadedFunction],
) -> Vec<Operand> {
    let steps_a_callee_while_decided = operation.plan_state_change()
        == PlanStateChange::CalleeSteps
        || callees.iter().any(|callee| callee.analysis.steps_as_halves);
    if steps_a_callee_while_decided || matches!(operation.key_kind(), Some(KeyKind::Output)) {
        return operation.inputs();
    }
    let mut pins = plan_inputs.to_vec();
    if let Some(KeyKind::FileVersion { path }) = operation.key_kind() {
        pins.push(path);
    }
    let slots_read = callees
        .iter()
        .flat_map(|callee| &callee.parameters_read_while_deciding);
    for &slot in slots_read {
        match argument_pins.get(slot) {
            Some(pin) => pins.push(*pin),
            None => return operation.inputs(),
        }
    }
    pins
}

/// What feeds `from` depends on from outside the function.
fn pin_leaves<'a>(
    function: &DataFunction,
    op_leaves: &'a [HashSet<Leaf>],
    from: Operand,
) -> impl Iterator<Item = Leaf> + 'a {
    let (from_op, from_outside) = match from {
        Operand::Op { op, .. } => (Some(&op_leaves[op.0]), None),
        operand => (None, operand_leaf(function, operand)),
    };
    from_op.into_iter().flatten().cloned().chain(from_outside)
}

/// What each op's key depends on from outside it, its operands' and the
/// functions it calls, `callee_leaves`, included.
fn op_leaves(function: &DataFunction, callee_leaves: &[Vec<ExternalLeaf>]) -> Vec<HashSet<Leaf>> {
    leaves_passed_on(function, callee_leaves, |_| true)
}

/// [`op_leaves`], but those an op keyed by what it gives depends on
/// (`KeyKind::Output`) stop at it: what reads it keeps its key while they
/// move, until what it gives moves.
fn leaves_moving_keys(
    function: &DataFunction,
    callee_leaves: &[Vec<ExternalLeaf>],
) -> Vec<HashSet<Leaf>> {
    leaves_passed_on(function, callee_leaves, |operation| {
        !matches!(operation.key_kind(), Some(KeyKind::Output))
    })
}

/// What each op depends on from outside the function: its own leaves, and
/// those of each operand that `passes_on` its leaves.
fn leaves_passed_on(
    function: &DataFunction,
    callee_leaves: &[Vec<ExternalLeaf>],
    passes_on: impl Fn(&Operation) -> bool,
) -> Vec<HashSet<Leaf>> {
    let operations = &function.code.operations;
    // In index order, so an op's operands are done before it.
    let mut leaves: Vec<HashSet<Leaf>> = Vec::with_capacity(operations.len());
    for (operation, from_callees) in operations.iter().zip(callee_leaves) {
        let mut all: HashSet<Leaf> = own_leaves(function, operation).collect();
        for from in operation.inputs() {
            if let Operand::Op { op, .. } = from
                && passes_on(&operations[op.0])
            {
                all.extend(leaves[op.0].iter().cloned());
            }
        }
        all.extend(from_callees.iter().cloned().map(Leaf::External));
        leaves.push(all);
    }
    leaves
}

/// What `operation` reads from outside directly: its own `ExternalLeaf`, and
/// what enters from outside the function through its pins - not its
/// operands', nor its callees'.
fn own_leaves<'a>(
    function: &'a DataFunction,
    operation: &'a Operation,
) -> impl Iterator<Item = Leaf> + 'a {
    let from_outside = operation
        .inputs()
        .into_iter()
        .filter_map(|from| operand_leaf(function, from));
    operation
        .external_leaf()
        .map(Leaf::External)
        .into_iter()
        .chain(from_outside)
}

/// The leaves of every reachable op and of what the function returns as is
/// from outside it: the external ones, and the parameters it reads.
fn function_leaves(
    function: &DataFunction,
    reachable: &[bool],
    op_leaves: &[HashSet<Leaf>],
) -> (Vec<ExternalLeaf>, Vec<usize>) {
    let output_leaves: Vec<Leaf> = function
        .code
        .output_pins()
        .filter_map(|output| operand_leaf(function, output))
        .collect();
    let reachable_leaves = op_leaves
        .iter()
        .enumerate()
        .filter(|(index, _)| reachable[*index])
        .flat_map(|(_, leaves)| leaves.iter());
    let mut external = BTreeSet::new();
    let mut arguments = BTreeSet::new();
    for leaf in reachable_leaves.chain(&output_leaves) {
        match leaf {
            Leaf::External(leaf) => {
                external.insert(leaf.clone());
            }
            Leaf::Parameter(slot) => {
                arguments.insert(*slot);
            }
        }
    }
    (
        external.into_iter().collect(),
        arguments.into_iter().collect(),
    )
}

/// `LoadedFunction::direct_leaves`. A leaf of an op the function does not
/// reach in a step is none of the function's, and is left out: a pull never
/// decides that op.
fn direct_leaves(
    function: &DataFunction,
    leaves: &[ExternalLeaf],
    parameters_read: &[usize],
) -> Vec<Vec<usize>> {
    let index_of = |leaf: &Leaf| match leaf {
        Leaf::External(external) => leaves.iter().position(|candidate| candidate == external),
        Leaf::Parameter(slot) => parameters_read
            .iter()
            .position(|candidate| candidate == slot)
            .map(|index| leaves.len() + index),
    };
    function
        .code
        .operations
        .iter()
        .map(|operation| {
            own_leaves(function, operation)
                .filter_map(|leaf| index_of(&leaf))
                .collect()
        })
        .collect()
}

impl FunctionAnalysis {
    /// What a pull in `scope` computing the `wanted` outputs runs.
    // TODO(Runtime) reachability is per op: a call reached for one of its
    // outputs reaches every argument it passes, those its callee reads only
    // for an output nobody wants included; and a call's leaves are those of
    // all its outputs, so one moving for an unread output decides the call
    // again (its ops keep their keys). Per-output parameter reads and leaves
    // of the callee would leave both out.
    pub(super) fn masks(&self, scope: PullScope, wanted: WantedOutputs) -> Arc<PullMasks> {
        let every_output = WantedOutputs::all(self.output_reach.reachable_by_output.len());
        // A step half wants no output.
        if scope == PullScope::StepHalf || wanted == every_output {
            return Arc::clone(&self.every_output_masks[scope_index(scope)]);
        }
        let mut partial = lock(&self.partial_masks);
        let masks = partial.entry((scope, wanted)).or_insert_with(|| {
            Arc::new(
                self.output_reach
                    .masks(scope, wanted, &self.reachable_in_step_half),
            )
        });
        Arc::clone(masks)
    }

    /// The half of its function `op` is in.
    pub(super) fn half_of(&self, op: OpIndex) -> FunctionHalf {
        if self.reachable_in_step_half[op.0] {
            FunctionHalf::Step
        } else {
            FunctionHalf::Output
        }
    }

    /// The analysis of `function`, whose ops call `callees`, loaded; what
    /// each op's key depends on from outside it (`op_leaves`); and the pins
    /// read while deciding each op (`pins_read_while_deciding`).
    fn new(
        function: &DataFunction,
        callees: &[Vec<&LoadedFunction>],
    ) -> (Self, Vec<HashSet<Leaf>>, Vec<Vec<Operand>>) {
        let count = function.code.operations.len();
        let callee_leaves = callee_leaves(callees);
        let op_leaves = op_leaves(function, &callee_leaves);
        let sinks: Vec<bool> = function
            .code
            .operations
            .iter()
            .map(Operation::is_sink)
            .collect();
        let mut is_root = sinks.clone();
        let output_ops: Vec<Option<OpIndex>> = function
            .code
            .output_pins()
            .map(|output| output.op())
            .collect();
        let reachable_by_output = output_ops
            .iter()
            .map(|op| {
                let mut is_its_op = vec![false; count];
                if let Some(op) = op {
                    is_root[op.0] = true;
                    is_its_op[op.0] = true;
                }
                reachable_ops(function, &is_its_op)
            })
            .collect();
        let output_reach = OutputReach {
            reachable_by_output,
            output_ops,
            sinks,
        };
        let step_roots: Vec<bool> = (0..count)
            .map(|index| {
                let operation = &function.code.operations[index];
                operation.is_sink()
                    || operation.plan_state_change() != PlanStateChange::Nothing
                    || callees[index]
                        .iter()
                        .any(|callee| callee.analysis.has_step_half)
            })
            .collect();
        let reachable_in_step_half = reachable_ops(function, &step_roots);
        let every_output = WantedOutputs::all(function.code.outputs.len());
        let every_output_masks =
            [PullScope::Step, PullScope::StepHalf, PullScope::Render].map(|scope| {
                Arc::new(output_reach.masks(scope, every_output, &reachable_in_step_half))
            });
        let reachable = every_output_masks[scope_index(PullScope::Step)]
            .decided
            .to_vec();
        let operands: Vec<Vec<OpIndex>> = function
            .code
            .operations
            .iter()
            .map(Operation::input_operations)
            .collect();
        let consumers = consumers(&operands, &reachable);
        let plan_inputs: Vec<Vec<Operand>> = function
            .code
            .operations
            .iter()
            .map(Operation::plan_inputs)
            .collect();
        let argument_pins: Vec<Vec<Operand>> = function
            .code
            .operations
            .iter()
            .map(Operation::argument_pins)
            .collect();
        let pins_read_while_deciding: Vec<Vec<Operand>> = (0..count)
            .map(|index| {
                pins_read_while_deciding(
                    &function.code.operations[index],
                    &plan_inputs[index],
                    &argument_pins[index],
                    &callees[index],
                )
            })
            .collect();
        let read_while_deciding =
            ops_read_while_deciding(function, &reachable, &pins_read_while_deciding);
        let lends_its_entry = entry_lending_reads(function);
        let lending_chains = lending_chains(function, &lends_its_entry);
        let mut between_lent_entry_and_write = vec![false; count];
        for op in lending_chains.iter().flat_map(|chain| &chain.between) {
            between_lent_entry_and_write[op.0] = true;
        }
        // TODO(Runtime) the device-object exemption stands for "costly to
        // make, cheap to hold, its key stable across steps", which the op's
        // measured `self_cpu_time` and `keys_moving_every_step` could decide
        // for any op - a bake, an expensive CPU op - replacing this list of
        // reasons.
        let publishes_when_made: Vec<bool> = (function.code.operations.iter().enumerate())
            .map(|(index, operation)| {
                operation.is_job() || read_while_deciding[index] || operation.makes_device_objects()
            })
            .collect();
        let publishes = publishing_ops(
            function,
            &OpAnalyses {
                reachable: &reachable,
                is_root: &is_root,
                consumers: &consumers,
                leaves_moving_keys: &leaves_moving_keys(function, &callee_leaves),
                moves_every_step: &keys_moving_every_step(function),
                reachable_by_an_output: &every_output_masks[scope_index(PullScope::Render)].decided,
                publishes_when_made: &publishes_when_made,
                lends_its_entry: &lends_its_entry,
                between_lent_entry_and_write: &between_lent_entry_and_write,
            },
        );
        let calls_at_load = callees
            .iter()
            .map(|callees| {
                if callees.is_empty() {
                    CallsAtLoad::NoCall
                } else if callees.iter().all(|callee| callee.runs_at_load) {
                    CallsAtLoad::CanRun
                } else {
                    CallsAtLoad::NeedAFrame
                }
            })
            .collect();
        let steps_as_halves = steps_as_halves(function, &reachable, &reachable_in_step_half);
        let analysis = Self {
            input_pins: function
                .code
                .operations
                .iter()
                .map(Operation::inputs)
                .collect(),
            reads_files: file_reading_ops(function, &operands),
            operands,
            reachable_in_step: reachable,
            has_step_half: reachable_in_step_half.contains(&true),
            steps_as_halves,
            reachable_in_step_half,
            output_reach,
            every_output_masks,
            partial_masks: Mutex::new(HashMap::new()),
            roots: (0..count)
                .filter(|&index| is_root[index])
                .map(OpIndex)
                .collect(),
            is_root,
            output_readers: output_readers(function),
            publishes,
            publishes_when_made,
            calls_at_load,
            plan_inputs,
            argument_pins,
            lends_its_entry,
            lending_chains,
            between_lent_entry_and_write,
        };
        (analysis, op_leaves, pins_read_while_deciding)
    }
}

/// Where `FunctionAnalysis::every_output_masks` holds the masks of `scope`.
fn scope_index(scope: PullScope) -> usize {
    match scope {
        PullScope::Step => 0,
        PullScope::StepHalf => 1,
        PullScope::Render => 2,
    }
}

/// `FunctionAnalysis::output_readers`.
fn output_readers(function: &DataFunction) -> Vec<Vec<(usize, OutputReader)>> {
    let mut readers: Vec<Vec<(usize, OutputReader)>> =
        vec![Vec::new(); function.code.operations.len()];
    let mut read = |from: Operand, reader: OutputReader| {
        if let Operand::Op { op, output } = from
            && !readers[op.0].contains(&(output, reader))
        {
            readers[op.0].push((output, reader));
        }
    };
    for (index, operation) in function.code.operations.iter().enumerate() {
        for from in operation.inputs() {
            read(from, OutputReader::Op(OpIndex(index)));
        }
    }
    for (output, from) in function.code.output_pins().enumerate() {
        read(from, OutputReader::DataFunctionOutput(output));
    }
    readers
}

/// Each op's consumers among the `reachable` ops, in index order, from each
/// op's distinct `operands`.
fn consumers(operands: &[Vec<OpIndex>], reachable: &[bool]) -> Vec<Vec<OpIndex>> {
    let mut consumers: Vec<Vec<OpIndex>> = vec![Vec::new(); operands.len()];
    for (index, operands) in operands.iter().enumerate() {
        if reachable[index] {
            for operand in operands {
                consumers[operand.0].push(OpIndex(index));
            }
        }
    }
    consumers
}

/// `FunctionAnalysis::read_while_deciding`.
fn ops_read_while_deciding(
    function: &DataFunction,
    reachable: &[bool],
    pins_read_while_deciding: &[Vec<Operand>],
) -> Vec<bool> {
    let mut read = vec![false; function.code.operations.len()];
    for (index, pins) in pins_read_while_deciding.iter().enumerate() {
        if reachable[index] {
            for op in pins.iter().filter_map(Operand::op) {
                read[op.0] = true;
            }
        }
    }
    read
}

/// What `publishing_ops` combines, each computed once for every op.
struct OpAnalyses<'a> {
    reachable: &'a [bool],
    is_root: &'a [bool],
    consumers: &'a [Vec<OpIndex>],
    leaves_moving_keys: &'a [HashSet<Leaf>],
    moves_every_step: &'a [bool],
    /// What a render may decide: the ops some output depends on.
    reachable_by_an_output: &'a [bool],
    publishes_when_made: &'a [bool],
    lends_its_entry: &'a [bool],
    between_lent_entry_and_write: &'a [bool],
}

/// `FunctionAnalysis::publishes`: a root's output, one published as it is
/// made (`FunctionAnalysis::publishes_when_made`), and one a consumer re-reads
/// while it stays valid, its key moving with fewer leaves than the consumer's
/// (`leaves_moving_keys`), unless it is in a lending chain (`LendingChain`). Never a fresh allocation's (`KeyKind::Fresh`), which
/// holds nothing worth keeping.
///
/// A key moving with every step (`keys_moving_every_step`) stays valid
/// within its step alone: only a consumer a render may run re-reads it.
/// Kept for one running in steps alone, it would never be found again, and
/// would make that consumer copy it to write it.
fn publishing_ops(function: &DataFunction, analyses: &OpAnalyses) -> Vec<bool> {
    function
        .code
        .operations
        .iter()
        .enumerate()
        .map(|(index, operation)| {
            analyses.reachable[index]
                && !operation.is_sink()
                && !operation.is_callee_output()
                && !matches!(operation.key_kind(), Some(KeyKind::Fresh))
                // What it lends is written in place by its reader, which it
                // is handed over to.
                && !analyses.lends_its_entry[index]
                && (analyses.is_root[index]
                    || analyses.publishes_when_made[index]
                    || (!analyses.between_lent_entry_and_write[index]
                        && analyses.consumers[index].iter().any(|consumer| {
                            let leaves = analyses.leaves_moving_keys;
                            (!analyses.moves_every_step[index]
                                || analyses.reachable_by_an_output[consumer.0])
                                && !leaves[consumer.0].is_subset(&leaves[index])
                        })))
        })
        .collect()
}

/// Each op whose key moves with every step of its call: a fresh allocation
/// (`KeyKind::Fresh`, keyed by the steps its call ran), or one chaining the
/// key of such an op. Not an op keyed by what it gives (`KeyKind::Output`),
/// nor one making calls, keyed by its callees' outputs: neither chains its
/// operands' keys.
fn keys_moving_every_step(function: &DataFunction) -> Vec<bool> {
    let operations = &function.code.operations;
    // In index order, so an op's operands are done before it.
    let mut moves = vec![false; operations.len()];
    for (index, operation) in operations.iter().enumerate() {
        moves[index] = match operation.key_kind() {
            Some(KeyKind::Fresh) => true,
            Some(
                KeyKind::Pure
                | KeyKind::AudioCapture
                | KeyKind::FileVersion { .. }
                | KeyKind::TableVersion { .. },
            ) => (operation.input_operations().iter()).any(|operand| moves[operand.0]),
            Some(KeyKind::Output) | None => false,
        };
    }
    moves
}

/// `FunctionAnalysis::lending_chains`: one per read lending its entry.
fn lending_chains(function: &DataFunction, lends_its_entry: &[bool]) -> Vec<LendingChain> {
    let count = function.code.operations.len();
    let mut chains = Vec::new();
    for (read_index, operation) in function.code.operations.iter().enumerate() {
        let Operation::StateRead(read) = operation else {
            continue;
        };
        if !lends_its_entry[read_index] {
            continue;
        }
        // Operands come before consumers, so a forward walk sees every
        // operand before its consumer.
        let mut from_the_read = vec![false; count];
        from_the_read[read_index] = true;
        for index in read_index + 1..count {
            from_the_read[index] = (function.code.operations[index].input_operations().iter())
                .any(|operand| from_the_read[operand.0]);
        }
        // A lending read's state has one write (`entry_lending_reads`).
        let Some(write) = (function.code.operations.iter())
            .position(|other| matches!(other, Operation::StateWrite(write) if write.id == read.id))
        else {
            continue;
        };
        let mut is_write = vec![false; count];
        is_write[write] = true;
        let to_the_write = reachable_ops(function, &is_write);
        chains.push(LendingChain {
            write: OpIndex(write),
            between: (0..count)
                .filter(|&index| {
                    index != read_index
                        && index != write
                        && from_the_read[index]
                        && to_the_write[index]
                })
                .map(OpIndex)
                .collect(),
        });
    }
    chains
}

/// `FunctionAnalysis::reads_files`.
fn file_reading_ops(function: &DataFunction, operands: &[Vec<OpIndex>]) -> Vec<bool> {
    // In index order, so an op's operands are done before it.
    let mut reads_files = vec![false; function.code.operations.len()];
    for (index, operation) in function.code.operations.iter().enumerate() {
        reads_files[index] =
            operation.reads_files() || operands[index].iter().any(|operand| reads_files[operand.0]);
    }
    reads_files
}

/// What `operand` depends on from outside the function, unless it is an op's
/// output (whose leaves are the op's) or a constant (part of the function).
fn operand_leaf(function: &DataFunction, operand: Operand) -> Option<Leaf> {
    match operand {
        Operand::Op { .. } | Operand::Constant(_) => None,
        Operand::Stored(index) => function
            .code
            .stored_reads
            .get(index.0)
            .map(|read| Leaf::External(ExternalLeaf::Stored(read.key.clone()))),
        Operand::Parameter(parameter) => Some(Leaf::Parameter(parameter)),
    }
}

/// Every operand must come before its consumer, and every index must be in
/// range: what codegen guarantees (`DataFunction::add_operation`) and the
/// executor relies on, so a violation is a compiler bug.
fn verify_operand_order(function: &DataFunction) -> Result<()> {
    let verify = |from: Operand, consumer: usize| match from {
        Operand::Op { op, .. } if op.0 >= consumer => Err(internal_error!(
            "operation {consumer} reads operation {}, which comes after it (compiler bug)",
            op.0
        )),
        Operand::Constant(index) if index.0 >= function.code.constants.len() => {
            Err(internal_error!(
                "operation {consumer} reads constant {}, which does not exist (compiler bug)",
                index.0
            ))
        }
        Operand::Stored(index) if index.0 >= function.code.stored_reads.len() => {
            Err(internal_error!(
                "operation {consumer} reads the stored value {}, which the function does not declare (compiler bug)",
                index.0
            ))
        }
        Operand::Parameter(parameter) if !function.code.parameters.contains_key(&parameter) => {
            Err(internal_error!(
                "operation {consumer} reads parameter {parameter}, which the function does not declare (compiler bug)"
            ))
        }
        Operand::Op { .. } | Operand::Constant(_) | Operand::Stored(_) | Operand::Parameter(_) => {
            Ok(())
        }
    };
    for (consumer, operation) in function.code.operations.iter().enumerate() {
        for from in operation.inputs() {
            verify(from, consumer)?;
        }
    }
    for output in function.code.output_pins() {
        verify(output, function.code.operations.len())?;
    }
    Ok(())
}

/// `FunctionAnalysis::steps_as_halves`: a state read a step reaches outside
/// its step half, at a number of steps ago that is not a constant of 1 or
/// more. Decided with the step half in one pull, it would be decided before
/// the step's write runs (`275-State Seeds.md`).
fn steps_as_halves(
    function: &DataFunction,
    reachable: &[bool],
    reachable_in_step_half: &[bool],
) -> bool {
    (function.code.operations.iter().enumerate()).any(|(index, operation)| {
        let Operation::StateRead(read) = operation else {
            return false;
        };
        let in_the_past = matches!(
            steps_ago_constant(function, &read.steps_ago),
            Some(steps_ago) if steps_ago >= 1
        );
        reachable[index] && !reachable_in_step_half[index] && !in_the_past
    })
}

/// The number of steps ago a state read reads, when it is a constant.
fn steps_ago_constant(function: &DataFunction, pin: &InputPin<DtyInteger>) -> Option<i64> {
    match pin.from {
        Operand::Constant(index) => match function.code.constant(index) {
            Ok(Value::Integer(IntegerValue(steps_ago))) => Some(*steps_ago),
            Ok(_) | Err(_) => None,
        },
        Operand::Op { .. } | Operand::Parameter(_) | Operand::Stored(_) => None,
    }
}

/// `FunctionAnalysis::lends_its_entry`: the read of a state of depth 1, 1 step
/// ago, feeding through an op the state's only write and no output, every
/// other read of it 0 steps ago. It takes its entry out of the history, which
/// keeps it aside until its reader holds it alone, to write it in place, and
/// puts it back when the step ends before then (`lend_state`,
/// `225-Ownership and In-Place Writes.md`, `276-State Entry Lending.md`).
fn entry_lending_reads(function: &DataFunction) -> Vec<bool> {
    let count = function.code.operations.len();
    let steps_ago_constant = |pin: &InputPin<DtyInteger>| steps_ago_constant(function, pin);
    let read_by_an_output = {
        let mut outputs = vec![false; count];
        for op in function.code.output_pins().filter_map(|from| from.op()) {
            outputs[op.0] = true;
        }
        reachable_ops(function, &outputs)
    };
    let mut lends = vec![false; count];
    for (index, operation) in function.code.operations.iter().enumerate() {
        let Operation::StateRead(read) = operation else {
            continue;
        };
        if read_by_an_output[index] {
            continue;
        }
        let depth_is_one = (function.code.state(read.id))
            .is_ok_and(|declaration| declaration.history_depth.get() == 1);
        if !depth_is_one || steps_ago_constant(&read.steps_ago) != Some(1) {
            continue;
        }
        let mut writes = Vec::new();
        let mut others_read_this_step = true;
        for (other_index, other) in function.code.operations.iter().enumerate() {
            match other {
                Operation::StateWrite(write) if write.id == read.id => writes.push(other_index),
                Operation::StateRead(other) if other.id == read.id && other_index != index => {
                    others_read_this_step &= steps_ago_constant(&other.steps_ago) == Some(0);
                }
                _ => {}
            }
        }
        let [write] = writes[..] else {
            continue;
        };
        // Stored as it is, nothing writes it in place: nothing to lend for.
        let written_as_read = matches!(
            &function.code.operations[write],
            Operation::StateWrite(write) if write.next.from == Operand::Op { op: OpIndex(index), output: 0 }
        );
        if written_as_read {
            continue;
        }
        let mut feeds_the_write = vec![false; count];
        feeds_the_write[write] = true;
        lends[index] = others_read_this_step && reachable_ops(function, &feeds_the_write)[index];
    }
    lends
}

/// Which ops a root depends on: the ones a pull may run.
fn reachable_ops(function: &DataFunction, is_root: &[bool]) -> Vec<bool> {
    let mut reachable = is_root.to_vec();
    // Operands come before consumers, so a reverse walk marks every
    // dependency before passing it.
    for index in (0..function.code.operations.len()).rev() {
        if reachable[index] {
            for operand in function.code.operations[index].input_operations() {
                reachable[operand.0] = true;
            }
        }
    }
    reachable
}
