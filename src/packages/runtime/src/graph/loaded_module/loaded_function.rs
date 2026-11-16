// TODO(Runtime) see `call_pull.rs`: an `OpTable<T>` indexed by `OpIndex`.
#![expect(
    clippy::indexing_slicing,
    reason = "a per-op table is sized to its function's operations, and an `OpIndex` is one of them"
)]

use super::call_pull::warmable_ops;
use super::state::CallMemory;
use crate::graph::PullKind;
use crate::graph::key_pass::{ExternalLeaf, Leaf};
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
    pub(super) plan: ExecutionPlan,
    /// What the function reads from outside its arguments - variables, the
    /// render size, files - its callees' included. Sorted.
    pub(super) leaves: Vec<ExternalLeaf>,
    /// The arguments whose data a pull of the function reads while it decides
    /// its ops, before it runs any (`CallPull::decide`): those feeding an
    /// op's plan, or what an op passes to a callee reading its own while
    /// deciding. Its caller gives it their data along with their keys.
    /// Sorted.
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

/// An op reading an output, by the output: its op and its index.
type ReaderOfOutput = HashMap<(OpIndex, usize), OpIndex>;

/// What `LoadedModule::load` derives from a function, so a pull only reads
/// it: which ops a pull may run, which outputs may outlive it, and when the
/// others are dropped or handed over. The runtime computes it rather than
/// trusting the module: a wrong answer here frees a texture something still
/// reads.
#[derive(Debug)]
pub(super) struct ExecutionPlan {
    /// The output or a sink depends on the op: what a step may run.
    pub(super) reachable_in_step: Vec<bool>,
    /// The output depends on the op: what a render may run.
    pub(super) reachable_in_render: Vec<bool>,
    /// The output op, or a sink.
    pub(super) is_root: Vec<bool>,
    /// The op's output may be kept in the store: the function's output, or
    /// one a consumer re-reads while it stays valid. Never a sink
    /// (`219-Cache Store.md`).
    pub(super) publishes: Vec<bool>,
    /// What feeds each op's input pins, in order (`Operation::inputs`).
    pub(super) input_pins: Vec<Vec<OutputPinRef>>,
    /// Each op's distinct operands (`Operation::input_operations`).
    pub(super) operands: Vec<Vec<OpIndex>>,
    /// The consumer with the highest index: after it ran, an unpublished
    /// output is dropped and its memory free for the next op.
    pub(super) last_reader: Vec<Option<OpIndex>>,
    /// By reader, the outputs, by op and output index, handed over to it,
    /// their last reader: neither kept past the pull nor a root's, and read
    /// by one pin of it, so the pull moves each out of its transients before
    /// that reader runs, which may then own it and write into it in place -
    /// when no earlier reader kept a reference to it
    /// (`225-Ownership and In-Place Writes.md`).
    pub(super) handed_over_to: Vec<Vec<(OpIndex, usize)>>,
    /// The op reads a file, or is downstream of one that does: its result
    /// can fail for a reason that comes and goes - a missing file, in a
    /// scene not shown - so a warm-up failure is left for the frame that
    /// needs it.
    pub(super) reads_files: Vec<bool>,
    pub(super) calls_at_load: Vec<CallsAtLoad>,
    /// The input pins whose data each op's plan reads (`Operation::plan_inputs`).
    pub(super) plan_inputs: Vec<Vec<OutputPinRef>>,
    /// The op's data is read while the pull decides another op, before
    /// running anything: it feeds a plan input, or an argument a callee reads
    /// while deciding. Published whenever it runs, so the next pull finds it
    /// rather than run it again just to decide.
    pub(super) feeds_plan: Vec<bool>,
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
            if operation.makes_calls() == (operation.call_slots(&function)? == CallSlots::None) {
                return Err(internal_error!(
                    "operation \"{}\" has call slots but no planner, or a planner but no call slot",
                    operation.display_label()
                ));
            }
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
        // A function an op calls reads arguments while deciding.
        let callees_decide_on_arguments: Vec<bool> = callees
            .iter()
            .map(|callees| {
                callees
                    .iter()
                    .any(|callee| !callee.arguments_read_while_deciding.is_empty())
            })
            .collect();
        let (plan, op_leaves) =
            ExecutionPlan::new(&function, &callees, &callees_decide_on_arguments);
        let leaves = external_leaves(&function, &plan.reachable_in_step, &op_leaves);
        let arguments_read_while_deciding = arguments_read_while_deciding(
            &function,
            &plan,
            &callees_decide_on_arguments,
            &op_leaves,
        );
        // What its callees read is in its leaves already.
        let runs_at_load = !leaves.iter().any(ExternalLeaf::is_provided_by_a_frame)
            && function
                .operations
                .iter()
                .enumerate()
                .filter(|(index, _)| plan.reachable_in_step[*index])
                .all(|(index, operation)| {
                    operation.is_warmable() && plan.calls_at_load[index] != CallsAtLoad::NeedAFrame
                });
        let retentions = warmable_ops(&function, &plan.calls_at_load, true)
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
            plan,
            leaves,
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

/// `LoadedFunction::arguments_read_while_deciding`: over every op a step
/// may decide, the arguments its plan inputs come from, and every argument
/// it reads when a function it calls reads arguments while deciding.
fn arguments_read_while_deciding(
    function: &Function,
    plan: &ExecutionPlan,
    callees_decide_on_arguments: &[bool],
    op_leaves: &[HashSet<Leaf>],
) -> Vec<usize> {
    let pin_leaves = |from: &OutputPinRef| -> Vec<Leaf> {
        match from {
            OutputPinRef::Operation { op, .. } => op_leaves[op.0].iter().cloned().collect(),
            OutputPinRef::Source(source) => source_leaf(&function.sources[source.0])
                .into_iter()
                .collect(),
        }
    };
    let mut read = BTreeSet::new();
    for index in 0..function.operations.len() {
        if !plan.reachable_in_step[index] {
            continue;
        }
        let mut leaves: Vec<Leaf> = plan.plan_inputs[index]
            .iter()
            .flat_map(pin_leaves)
            .collect();
        if callees_decide_on_arguments[index] {
            leaves.extend(op_leaves[index].iter().cloned());
        }
        read.extend(leaves.into_iter().filter_map(|leaf| match leaf {
            Leaf::Argument(slot) => Some(slot),
            Leaf::External(_) => None,
        }));
    }
    read.into_iter().collect()
}

/// What each op's key depends on from outside it, its operands' and the
/// functions it calls, `callee_leaves`, included.
fn op_leaves(function: &Function, callee_leaves: &[Vec<ExternalLeaf>]) -> Vec<HashSet<Leaf>> {
    // In index order, so an op's operands are done before it.
    let mut leaves: Vec<HashSet<Leaf>> = Vec::with_capacity(function.operations.len());
    for (operation, from_callees) in function.operations.iter().zip(callee_leaves) {
        let mut own: HashSet<Leaf> = operation
            .key_kind()
            .external_leaf()
            .map(Leaf::External)
            .into_iter()
            .collect();
        for from in operation.inputs() {
            match from {
                OutputPinRef::Operation { op, .. } => own.extend(leaves[op.0].iter().cloned()),
                OutputPinRef::Source(source) => {
                    own.extend(source_leaf(&function.sources[source.0]))
                }
            }
        }
        own.extend(from_callees.iter().cloned().map(Leaf::External));
        leaves.push(own);
    }
    leaves
}

/// What the function reads from outside: every reachable op's, and a source
/// it returns as is, except its arguments, which its callers key themselves.
fn external_leaves(
    function: &Function,
    reachable: &[bool],
    op_leaves: &[HashSet<Leaf>],
) -> Vec<ExternalLeaf> {
    let output_leaf = match function.output_pin() {
        Some(OutputPinRef::Source(source)) => source_leaf(&function.sources[source.0]),
        Some(OutputPinRef::Operation { .. }) | None => None,
    };
    let reachable_leaves = op_leaves
        .iter()
        .enumerate()
        .filter(|(index, _)| reachable[*index])
        .flat_map(|(_, leaves)| leaves.iter());
    let external: BTreeSet<ExternalLeaf> = reachable_leaves
        .chain(output_leaf.as_ref())
        .filter_map(|leaf| match leaf {
            Leaf::External(leaf) => Some(leaf.clone()),
            Leaf::Argument(_) => None,
        })
        .collect();
    external.into_iter().collect()
}

impl ExecutionPlan {
    /// What a pull of `kind` may run.
    pub(super) fn reachable(&self, kind: PullKind) -> &[bool] {
        match kind {
            PullKind::Step => &self.reachable_in_step,
            PullKind::Render => &self.reachable_in_render,
        }
    }

    /// The plan of `function`, whose ops call `callees`, loaded - some of
    /// which read arguments while deciding, by op; and what each op's key
    /// depends on from outside it (`op_leaves`).
    fn new(
        function: &Function,
        callees: &[Vec<&LoadedFunction>],
        callees_decide_on_arguments: &[bool],
    ) -> (Self, Vec<HashSet<Leaf>>) {
        let count = function.operations.len();
        let callee_leaves = callee_leaves(callees);
        let op_leaves = op_leaves(function, &callee_leaves);
        let output_op = match function.output_pin() {
            Some(OutputPinRef::Operation { op, .. }) => Some(op),
            Some(OutputPinRef::Source(_)) | None => None,
        };
        let mut is_root: Vec<bool> = function.operations.iter().map(Operation::is_sink).collect();
        let mut is_output = vec![false; count];
        if let Some(op) = output_op {
            is_root[op.0] = true;
            is_output[op.0] = true;
        }
        let reachable = reachable_ops(function, &is_root);
        let reachable_in_render = reachable_ops(function, &is_output);
        let (consumers, output_last_reader) = readers(function, &reachable);
        let plan_inputs: Vec<Vec<OutputPinRef>> = function
            .operations
            .iter()
            .map(Operation::plan_inputs)
            .collect();
        let feeds_plan = feeding_plans(
            function,
            &reachable,
            &plan_inputs,
            callees_decide_on_arguments,
        );
        let publishes = publishing_ops(
            function,
            &reachable,
            &is_root,
            &consumers,
            &op_leaves,
            &feeds_plan,
        );
        let handed_over_to =
            handed_over_outputs(function, output_last_reader, &is_root, &publishes);
        let operands: Vec<Vec<OpIndex>> = function
            .operations
            .iter()
            .map(Operation::input_operations)
            .collect();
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
        let plan = Self {
            input_pins: function.operations.iter().map(Operation::inputs).collect(),
            reads_files: file_reading_ops(function, &operands),
            operands,
            reachable_in_step: reachable,
            reachable_in_render,
            is_root,
            publishes,
            last_reader: last_readers(&consumers),
            handed_over_to,
            calls_at_load,
            plan_inputs,
            feeds_plan,
        };
        (plan, op_leaves)
    }
}

/// Each op's consumers among the `reachable` ops, in index order, and the
/// last of them reading each output.
fn readers(function: &Function, reachable: &[bool]) -> (Vec<Vec<OpIndex>>, ReaderOfOutput) {
    let mut consumers: Vec<Vec<OpIndex>> = vec![Vec::new(); function.operations.len()];
    let mut output_last_reader = ReaderOfOutput::new();
    for (index, operation) in function.operations.iter().enumerate() {
        if !reachable[index] {
            continue;
        }
        let consumer = OpIndex(index);
        for from in operation.inputs() {
            if let OutputPinRef::Operation { op, output } = from {
                output_last_reader.insert((op, output), consumer);
                if consumers[op.0].last() != Some(&consumer) {
                    consumers[op.0].push(consumer);
                }
            }
        }
    }
    (consumers, output_last_reader)
}

/// `ExecutionPlan::feeds_plan`.
fn feeding_plans(
    function: &Function,
    reachable: &[bool],
    plan_inputs: &[Vec<OutputPinRef>],
    callees_decide_on_arguments: &[bool],
) -> Vec<bool> {
    let mut feeds = vec![false; function.operations.len()];
    for (index, operation) in function.operations.iter().enumerate() {
        if !reachable[index] {
            continue;
        }
        for from in &plan_inputs[index] {
            if let OutputPinRef::Operation { op, .. } = from {
                feeds[op.0] = true;
            }
        }
        if callees_decide_on_arguments[index] {
            for operand in operation.input_operations() {
                feeds[operand.0] = true;
            }
        }
    }
    feeds
}

/// `ExecutionPlan::publishes`: a root's output, a job's - slow to compute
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
    feeds_plan: &[bool],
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
                    || feeds_plan[index]
                    || consumers[index]
                        .iter()
                        .any(|consumer| !op_leaves[consumer.0].is_subset(&op_leaves[index])))
        })
        .collect()
}

/// `ExecutionPlan::handed_over_to`. To the last reader in a step's order,
/// whatever the number of readers: a render runs a subset of the step's ops
/// in the same order, so when it runs that reader, no op reading the output
/// runs after it either. A reader taking it on one pin while another pin
/// reads it would write what it reads, so it must read it on one pin.
fn handed_over_outputs(
    function: &Function,
    output_last_reader: ReaderOfOutput,
    is_root: &[bool],
    publishes: &[bool],
) -> Vec<Vec<(OpIndex, usize)>> {
    let mut handed_over_to = vec![Vec::new(); function.operations.len()];
    for ((op, output), reader) in output_last_reader {
        let reading_pins = function.operations[reader.0]
            .inputs()
            .into_iter()
            .filter(|&from| from == OutputPinRef::Operation { op, output })
            .count();
        if !is_root[op.0] && !publishes[op.0] && reading_pins == 1 {
            handed_over_to[reader.0].push((op, output));
        }
    }
    handed_over_to
}

/// `ExecutionPlan::last_reader`, from each op's `consumers`.
fn last_readers(consumers: &[Vec<OpIndex>]) -> Vec<Option<OpIndex>> {
    consumers
        .iter()
        .map(|consumers| consumers.iter().max_by_key(|consumer| consumer.0).copied())
        .collect()
}

/// `ExecutionPlan::reads_files`.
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
