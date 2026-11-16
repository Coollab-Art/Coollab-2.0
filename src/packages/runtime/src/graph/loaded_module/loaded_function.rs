// TODO(Runtime) see `call_pull.rs`: an `OpTable<T>` indexed by `OpIndex`.
#![expect(
    clippy::indexing_slicing,
    reason = "a per-op table is sized to its function's operations, and an `OpIndex` is one of them"
)]

use super::call_pull::warmable_ops;
use super::state::CallMemory;
use crate::graph::PullKind;
use crate::graph::keying::{ExternalLeaf, Leaf};
use crate::operations::FunctionId;
use crate::prelude::*;
use std::collections::{BTreeSet, HashSet};

#[derive(Debug)]
pub(super) struct LoadedFunction {
    pub(super) id: FunctionId,
    pub(super) function: Arc<Function>,
    /// Each op's configuration key, computed once.
    pub(super) config_keys: Vec<Key>,
    /// Each `Source::Constant`'s key, computed once; `None` for other sources.
    pub(super) constant_keys: Vec<Option<Key>>,
    pub(super) analysis: FunctionAnalysis,
    /// What the function reads from outside its arguments - variables, the
    /// render size, files - its callees' included.
    pub(super) leaves: Vec<ExternalLeaf>,
    /// The arguments a step of it reads: with `leaves`, all a pull of it
    /// depends on, what keeps a call still (`244-Keys Kept Across Pulls.md`).
    pub(super) arguments_read: Vec<usize>,
    /// By op, what it reads from outside itself directly - its own
    /// `ExternalLeaf`, the sources its pins read, not its operands' - as
    /// indices into `leaves` followed by `arguments_read`: an op none of
    /// which moved, its operands under the keys they had, keeps its key
    /// (`CallPull::kept_key`).
    pub(super) direct_leaves: Vec<Vec<usize>>,
    /// The arguments whose data a pull of the function reads while it decides
    /// its ops, before it runs any (`CallPull::decide`): those feeding an
    /// op's plan, or what an op passes to a callee reading its own while
    /// deciding. Its caller gives it their data along with their keys.
    pub(super) arguments_read_while_deciding: Vec<usize>,
    /// A call of it can run in a module's warm-up: every op a step of it
    /// may run is warmable, and it reads nothing a frame provides.
    pub(super) runs_at_load: bool,
    /// By op, how long the store keeps its outputs: `WhileBudgetAllows` for
    /// one the warm-up could run, every call made (`warmable_ops`) - its
    /// outputs never change. The store raises a device object to it anyway.
    retentions: Vec<Retention>,
}

impl LoadedFunction {
    #[expect(clippy::indexing_slicing, reason = "a per-op table, sized at load")]
    pub(super) fn retention_of(&self, op: OpIndex) -> Retention {
        self.retentions[op.0]
    }

    /// Whether a pull of `kind` wants `root`, one of the function's roots: a
    /// step wants its sinks too, a render the output alone.
    pub(super) fn is_wanted_root(&self, root: OpIndex, kind: PullKind) -> bool {
        kind == PullKind::Step || !self.function.operations[root.0].is_sink()
    }

    /// The memory of a call of the function that kept nothing yet.
    pub(super) fn fresh_memory(&self) -> CallMemory {
        CallMemory::new(self.function.operations.len())
    }
}

/// Whether the functions an op calls can run in a module's warm-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CallsAtLoad {
    NoCall,
    CanRun,
    NeedAFrame,
}

/// What `LoadedModule::load` derives from a function, so a pull only reads
/// it: which ops a pull may run, which outputs may outlive it, what its ops
/// read. The runtime computes it rather than trusting the module.
#[derive(Debug)]
pub(super) struct FunctionAnalysis {
    /// The output or a sink depends on the op: what a step may run.
    pub(super) reachable_in_step: Vec<bool>,
    /// The output depends on the op: what a render may run.
    pub(super) reachable_in_render: Vec<bool>,
    /// The output op, or a sink.
    pub(super) is_root: Vec<bool>,
    /// The ops `is_root` says are, in index order.
    pub(super) roots: Vec<OpIndex>,
    /// The op's output may be kept in the store (`publishing_ops`): never a
    /// sink's, nor a call's, which its callee keeps (`219-Cache Store.md`).
    /// One that may be is never handed over to its reader: the store may
    /// hold it.
    pub(super) publishes: Vec<bool>,
    /// What feeds each op's input pins, in order (`Operation::inputs`).
    pub(super) input_pins: Vec<Vec<OutputPinRef>>,
    /// Each op's distinct operands (`Operation::input_operations`).
    pub(super) operands: Vec<Vec<OpIndex>>,
    /// The op reads a file, or is downstream of one that does: its result
    /// can fail for a reason that comes and goes - a missing file, in a
    /// scene not shown - so a warm-up failure is left for the frame that
    /// needs it.
    pub(super) reads_files: Vec<bool>,
    pub(super) calls_at_load: Vec<CallsAtLoad>,
    /// The input pins whose data each op's plan reads (`Operation::plan_inputs`).
    pub(super) plan_inputs: Vec<Vec<OutputPinRef>>,
    /// The pins each op passes to its calls (`Planner::argument_pins`).
    pub(super) argument_pins: Vec<Vec<OutputPinRef>>,
    /// The op feeds a pin whose data the pull reads while it decides another
    /// op (`pins_read_while_deciding`): published whenever it runs, so the
    /// next pull finds it rather than run it again just to decide.
    pub(super) read_while_deciding: Vec<bool>,
}

impl LoadedFunction {
    /// `function` planned, against each function it calls, loaded.
    pub(super) fn new<'a>(
        id: FunctionId,
        function: Arc<Function>,
        callee: impl Fn(FunctionId) -> Result<&'a LoadedFunction>,
    ) -> Result<Self> {
        verify_operand_order(&function)?;
        for operation in &function.operations {
            operation.verify_supported()?;
            if let Some(placeholder) = operation.placeholder_while_pending() {
                placeholder.build_ahead();
            }
        }
        let config_keys = function
            .operations
            .iter()
            .map(|operation| operation.config_key(&function))
            .collect::<Result<_>>()?;
        let constant_keys = function
            .sources
            .iter()
            .map(|source| match source {
                Source::Constant(value) => Some(Key::of(value)),
                Source::Variable(_)
                | Source::RenderSize
                | Source::Date
                | Source::GraphInput { .. } => None,
            })
            .collect();
        // The functions each op calls.
        let callees = function
            .operations
            .iter()
            .map(|operation| {
                let ids = operation.call_slots(&function)?.into_functions();
                ids.into_iter().map(&callee).collect::<Result<Vec<_>>>()
            })
            .collect::<Result<Vec<_>>>()?;
        let (analysis, op_leaves, pins_read_while_deciding) =
            FunctionAnalysis::new(&function, &callees);
        let (leaves, arguments_read) =
            function_leaves(&function, &analysis.reachable_in_step, &op_leaves);
        let arguments_read_while_deciding = arguments_read_while_deciding(
            &function,
            &analysis,
            &pins_read_while_deciding,
            &op_leaves,
        );
        // What its callees read is in its leaves already.
        let runs_at_load = !leaves.iter().any(ExternalLeaf::is_provided_by_a_frame)
            && function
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
            .map(|is_constant| {
                if is_constant {
                    Retention::WhileBudgetAllows
                } else {
                    Retention::UntilIdle
                }
            })
            .collect();
        Ok(Self {
            id,
            analysis,
            direct_leaves: direct_leaves(&function, &leaves, &arguments_read),
            leaves,
            arguments_read,
            arguments_read_while_deciding,
            runs_at_load,
            retentions,
            function,
            config_keys,
            constant_keys,
        })
    }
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

/// `LoadedFunction::arguments_read_while_deciding`: those any pin read while
/// deciding an op a step may decide comes from.
fn arguments_read_while_deciding(
    function: &Function,
    analysis: &FunctionAnalysis,
    pins_read_while_deciding: &[Vec<OutputPinRef>],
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
                    Leaf::Argument(slot) => Some(slot),
                    Leaf::External(_) => None,
                }),
            );
        }
    }
    read.into_iter().collect()
}

/// The pins whose data deciding `operation` reads: its plan inputs, what it
/// passes at the argument slots its callees read while deciding - all its
/// pins when one of those is data it makes, or an earlier call's output -
/// and the path whose file's version keys it.
fn pins_read_while_deciding(
    operation: &Operation,
    plan_inputs: &[OutputPinRef],
    argument_pins: &[OutputPinRef],
    callees: &[&LoadedFunction],
) -> Vec<OutputPinRef> {
    let mut pins = plan_inputs.to_vec();
    if let Some(KeyKind::FileVersion { path }) = operation.key_kind() {
        pins.push(path);
    }
    let slots_read = callees
        .iter()
        .flat_map(|callee| &callee.arguments_read_while_deciding);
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
    function: &Function,
    op_leaves: &'a [HashSet<Leaf>],
    from: OutputPinRef,
) -> impl Iterator<Item = Leaf> + 'a {
    let (from_op, from_source) = match from {
        OutputPinRef::Operation { op, .. } => (Some(&op_leaves[op.0]), None),
        OutputPinRef::Source(source) => (None, source_leaf(&function.sources[source.0])),
    };
    from_op.into_iter().flatten().cloned().chain(from_source)
}

/// What each op's key depends on from outside it, its operands' and the
/// functions it calls, `callee_leaves`, included.
fn op_leaves(function: &Function, callee_leaves: &[Vec<ExternalLeaf>]) -> Vec<HashSet<Leaf>> {
    // In index order, so an op's operands are done before it.
    let mut leaves: Vec<HashSet<Leaf>> = Vec::with_capacity(function.operations.len());
    for (operation, from_callees) in function.operations.iter().zip(callee_leaves) {
        let mut all: HashSet<Leaf> = own_leaves(function, operation).collect();
        for from in operation.inputs() {
            if let OutputPinRef::Operation { op, .. } = from {
                all.extend(leaves[op.0].iter().cloned());
            }
        }
        all.extend(from_callees.iter().cloned().map(Leaf::External));
        leaves.push(all);
    }
    leaves
}

/// What `operation` reads from outside directly: its own `ExternalLeaf`, and
/// the sources its pins read - not its operands', nor its callees'.
fn own_leaves<'a>(
    function: &'a Function,
    operation: &'a Operation,
) -> impl Iterator<Item = Leaf> + 'a {
    let from_sources = operation
        .inputs()
        .into_iter()
        .filter_map(|from| match from {
            OutputPinRef::Source(source) => source_leaf(&function.sources[source.0]),
            OutputPinRef::Operation { .. } => None,
        });
    operation
        .external_leaf()
        .map(Leaf::External)
        .into_iter()
        .chain(from_sources)
}

/// The leaves of every reachable op and of a source the function returns as
/// is: the external ones, and the argument slots it reads.
fn function_leaves(
    function: &Function,
    reachable: &[bool],
    op_leaves: &[HashSet<Leaf>],
) -> (Vec<ExternalLeaf>, Vec<usize>) {
    let output_leaf = match function.output_pin() {
        Some(OutputPinRef::Source(source)) => source_leaf(&function.sources[source.0]),
        Some(OutputPinRef::Operation { .. }) | None => None,
    };
    let reachable_leaves = op_leaves
        .iter()
        .enumerate()
        .filter(|(index, _)| reachable[*index])
        .flat_map(|(_, leaves)| leaves.iter());
    let mut external = BTreeSet::new();
    let mut arguments = BTreeSet::new();
    for leaf in reachable_leaves.chain(output_leaf.as_ref()) {
        match leaf {
            Leaf::External(leaf) => {
                external.insert(leaf.clone());
            }
            Leaf::Argument(slot) => {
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
    function: &Function,
    leaves: &[ExternalLeaf],
    arguments_read: &[usize],
) -> Vec<Vec<usize>> {
    let index_of = |leaf: &Leaf| match leaf {
        Leaf::External(external) => leaves.iter().position(|candidate| candidate == external),
        Leaf::Argument(slot) => arguments_read
            .iter()
            .position(|candidate| candidate == slot)
            .map(|index| leaves.len() + index),
    };
    function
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
    /// What a pull of `kind` may run.
    pub(super) fn reachable(&self, kind: PullKind) -> &[bool] {
        match kind {
            PullKind::Step => &self.reachable_in_step,
            PullKind::Render => &self.reachable_in_render,
        }
    }

    /// The analysis of `function`, whose ops call `callees`, loaded; what
    /// each op's key depends on from outside it (`op_leaves`); and the pins
    /// read while deciding each op (`pins_read_while_deciding`).
    fn new(
        function: &Function,
        callees: &[Vec<&LoadedFunction>],
    ) -> (Self, Vec<HashSet<Leaf>>, Vec<Vec<OutputPinRef>>) {
        let count = function.operations.len();
        let callee_leaves = callee_leaves(callees);
        let op_leaves = op_leaves(function, &callee_leaves);
        let output_op = function.output_pin().and_then(|output| output.op());
        let mut is_root: Vec<bool> = function.operations.iter().map(Operation::is_sink).collect();
        let mut is_output = vec![false; count];
        if let Some(op) = output_op {
            is_root[op.0] = true;
            is_output[op.0] = true;
        }
        let reachable = reachable_ops(function, &is_root);
        let reachable_in_render = reachable_ops(function, &is_output);
        let operands: Vec<Vec<OpIndex>> = function
            .operations
            .iter()
            .map(Operation::input_operations)
            .collect();
        let consumers = consumers(&operands, &reachable);
        let plan_inputs: Vec<Vec<OutputPinRef>> = function
            .operations
            .iter()
            .map(Operation::plan_inputs)
            .collect();
        let argument_pins: Vec<Vec<OutputPinRef>> = function
            .operations
            .iter()
            .map(Operation::argument_pins)
            .collect();
        let pins_read_while_deciding: Vec<Vec<OutputPinRef>> = (0..count)
            .map(|index| {
                pins_read_while_deciding(
                    &function.operations[index],
                    &plan_inputs[index],
                    &argument_pins[index],
                    &callees[index],
                )
            })
            .collect();
        let read_while_deciding =
            ops_read_while_deciding(function, &reachable, &pins_read_while_deciding);
        let publishes = publishing_ops(
            function,
            &reachable,
            &is_root,
            &consumers,
            &op_leaves,
            &read_while_deciding,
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
        let analysis = Self {
            input_pins: function.operations.iter().map(Operation::inputs).collect(),
            reads_files: file_reading_ops(function, &operands),
            operands,
            reachable_in_step: reachable,
            reachable_in_render,
            roots: (0..count)
                .filter(|&index| is_root[index])
                .map(OpIndex)
                .collect(),
            is_root,
            publishes,
            calls_at_load,
            plan_inputs,
            argument_pins,
            read_while_deciding,
        };
        (analysis, op_leaves, pins_read_while_deciding)
    }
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
    function: &Function,
    reachable: &[bool],
    pins_read_while_deciding: &[Vec<OutputPinRef>],
) -> Vec<bool> {
    let mut read = vec![false; function.operations.len()];
    for (index, pins) in pins_read_while_deciding.iter().enumerate() {
        if reachable[index] {
            for op in pins.iter().filter_map(OutputPinRef::op) {
                read[op.0] = true;
            }
        }
    }
    read
}

/// `FunctionAnalysis::publishes`: a root's output, a job's - slow to compute
/// again, and what stands in for the op while its next job runs is found
/// there - one read while deciding another op, and one a consumer re-reads
/// while it stays valid, its key moving with fewer leaves than the
/// consumer's.
fn publishing_ops(
    function: &Function,
    reachable: &[bool],
    is_root: &[bool],
    consumers: &[Vec<OpIndex>],
    op_leaves: &[HashSet<Leaf>],
    read_while_deciding: &[bool],
) -> Vec<bool> {
    function
        .operations
        .iter()
        .enumerate()
        .map(|(index, operation)| {
            reachable[index]
                && !operation.is_sink()
                && !operation.is_callee_output()
                && (is_root[index]
                    || operation.is_job()
                    || read_while_deciding[index]
                    || consumers[index]
                        .iter()
                        .any(|consumer| !op_leaves[consumer.0].is_subset(&op_leaves[index])))
        })
        .collect()
}

/// `FunctionAnalysis::reads_files`.
fn file_reading_ops(function: &Function, operands: &[Vec<OpIndex>]) -> Vec<bool> {
    // In index order, so an op's operands are done before it.
    let mut reads_files = vec![false; function.operations.len()];
    for (index, operation) in function.operations.iter().enumerate() {
        reads_files[index] =
            operation.reads_files() || operands[index].iter().any(|operand| reads_files[operand.0]);
    }
    reads_files
}

fn source_leaf(source: &Source) -> Option<Leaf> {
    match source {
        Source::Constant(_) => None,
        Source::Variable(id) => Some(Leaf::External(ExternalLeaf::Variable(id.clone()))),
        Source::RenderSize => Some(Leaf::External(ExternalLeaf::RenderSize)),
        Source::GraphInput { slot, .. } => Some(Leaf::Argument(*slot)),
        // TODO(Runtime) Date source not produced yet.
        Source::Date => None,
    }
}

/// Every operand must come before its consumer, and every index must be in
/// range: what codegen guarantees (`Function::add_operation`) and the
/// executor relies on, so a violation is a compiler bug.
fn verify_operand_order(function: &Function) -> Result<()> {
    let verify = |from: OutputPinRef, consumer: usize| match from {
        OutputPinRef::Operation { op, .. } if op.0 >= consumer => Err(internal_error!(
            "operation {consumer} reads operation {}, which comes after it (compiler bug)",
            op.0
        )),
        OutputPinRef::Source(source) if source.0 >= function.sources.len() => Err(internal_error!(
            "operation {consumer} reads source {}, which does not exist (compiler bug)",
            source.0
        )),
        OutputPinRef::Operation { .. } | OutputPinRef::Source(_) => Ok(()),
    };
    for (consumer, operation) in function.operations.iter().enumerate() {
        for from in operation.inputs() {
            verify(from, consumer)?;
        }
    }
    if let Some(output) = function.output_pin() {
        verify(output, function.operations.len())?;
    }
    Ok(())
}

/// Which ops a root depends on: the ones a pull may run.
fn reachable_ops(function: &Function, is_root: &[bool]) -> Vec<bool> {
    let mut reachable = is_root.to_vec();
    // Operands come before consumers, so a reverse walk marks every
    // dependency before passing it.
    for index in (0..function.operations.len()).rev() {
        if reachable[index] {
            for operand in function.operations[index].input_operations() {
                reachable[operand.0] = true;
            }
        }
    }
    reachable
}
