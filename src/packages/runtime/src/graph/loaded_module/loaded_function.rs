// TODO(Runtime) see `call_pull.rs`: an `OpTable<T>` indexed by `OpIndex`.
#![expect(
    clippy::indexing_slicing,
    reason = "a per-op table is sized to its function's operations, and an `OpIndex` is one of them"
)]

use crate::graph::PullKind;
use crate::graph::key_pass::{ExternalLeaf, Leaf};
use crate::operations::FunctionId;
use crate::prelude::*;
use std::collections::{BTreeSet, HashSet};

#[derive(Debug)]
pub(super) struct LoadedFunction {
    pub(super) function: Arc<Function>,
    /// Each op's configuration key, computed once.
    pub(super) config_keys: Vec<Key>,
    /// Each `Source::Constant`'s key, computed once; `None` for other sources.
    pub(super) constant_keys: Vec<Option<Key>>,
    pub(super) plan: ExecutionPlan,
    /// What the function reads from outside its arguments - variables, the
    /// render size, files - its callees' included: what an op calling it
    /// folds into its key. Sorted: it is hashed in this order.
    pub(super) leaves: Vec<ExternalLeaf>,
    /// An op of the function, or of a function it calls, is a job: its
    /// output may be loading.
    pub(super) may_run_jobs: bool,
    /// A call of it can run in a module's warm-up: every op a step of it
    /// may run is warmable, and it reads nothing a frame provides.
    pub(super) runs_at_load: bool,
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
    /// Each op's distinct operands (`Operation::input_operations`).
    pub(super) operands: Vec<Vec<OpIndex>>,
    /// The consumer with the highest index: after it ran, an unpublished
    /// output is dropped and its memory free for the next op.
    pub(super) last_reader: Vec<Option<OpIndex>>,
    /// The outputs, by op and output index, handed over to their last
    /// reader, with that reader: neither kept past the pull nor a root's,
    /// and read by one pin of it, so the pull moves each out of its
    /// transients before that reader runs, which may then own it and write
    /// into it in place - when no earlier reader kept a reference to it
    /// (`225-Ownership and In-Place Writes.md`).
    pub(super) handed_over: ReaderOfOutput,
    /// The op reads a file, or is downstream of one that does: its result
    /// can fail for a reason that comes and goes - a missing file, in a
    /// scene not shown - so a warm-up failure is left for the frame that
    /// needs it.
    pub(super) reads_files: Vec<bool>,
    /// What the functions each op calls read from outside their arguments,
    /// which the op's key folds in: its own inputs do not show it.
    pub(super) callee_leaves: Vec<Vec<ExternalLeaf>>,
    /// A function the op calls runs jobs.
    pub(super) calls_job_functions: Vec<bool>,
    pub(super) calls_at_load: Vec<CallsAtLoad>,
}

impl LoadedFunction {
    /// `function` planned, against each function it calls, loaded.
    pub(super) fn new<'a>(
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
            .map(|operation| config_key(&function, operation))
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
        let (op_leaves, callee_leaves) =
            op_leaves(&function, |id| Ok(callee(id)?.leaves.as_slice()))?;
        let calls_job_functions = function
            .operations
            .iter()
            .map(|operation| {
                let callees = operation.call_slots(&function)?.functions();
                callees
                    .into_iter()
                    .map(|id| Ok(callee(id)?.may_run_jobs))
                    .collect::<Result<Vec<bool>>>()
                    .map(|runs| runs.contains(&true))
            })
            .collect::<Result<Vec<bool>>>()?;
        let may_run_jobs = calls_job_functions.contains(&true)
            || function.operations.iter().any(Operation::is_job);
        let calls_at_load = function
            .operations
            .iter()
            .map(|operation| {
                let callees = operation.call_slots(&function)?.functions();
                if callees.is_empty() {
                    return Ok(CallsAtLoad::NoCall);
                }
                for id in callees {
                    if !callee(id)?.runs_at_load {
                        return Ok(CallsAtLoad::NeedAFrame);
                    }
                }
                Ok(CallsAtLoad::CanRun)
            })
            .collect::<Result<Vec<_>>>()?;
        let plan = ExecutionPlan::new(
            &function,
            &op_leaves,
            callee_leaves,
            calls_job_functions,
            calls_at_load,
        );
        let leaves = external_leaves(&function, &plan.reachable_in_step, &op_leaves);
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
        Ok(Self {
            plan,
            leaves,
            may_run_jobs,
            runs_at_load,
            function,
            config_keys,
            constant_keys,
        })
    }
}

/// `operation`'s configuration. A state read's includes its state's
/// declaration, so two functions whose reads differ only in their initial
/// value key differently in the store every simulation shares.
fn config_key(function: &Function, operation: &Operation) -> Result<Key> {
    match operation {
        Operation::StateRead(read) => Ok(Key::of(&(operation, function.state(read.id)?))),
        _ => Ok(Key::of(operation)),
    }
}

/// What each op's key depends on from outside it, its operands' included,
/// and what of it comes from the functions the op calls.
#[expect(
    clippy::type_complexity,
    reason = "two per-op lists returned together, read once by the caller"
)]
fn op_leaves<'a>(
    function: &Function,
    leaves_of_callee: impl Fn(FunctionId) -> Result<&'a [ExternalLeaf]>,
) -> Result<(Vec<HashSet<Leaf>>, Vec<Vec<ExternalLeaf>>)> {
    let count = function.operations.len();
    let mut callee_leaves: Vec<Vec<ExternalLeaf>> = Vec::with_capacity(count);
    // In index order, so an op's operands are done before it.
    let mut leaves: Vec<HashSet<Leaf>> = Vec::with_capacity(count);
    for operation in &function.operations {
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
        let mut from_callees = Vec::new();
        for callee in operation.call_slots(function)?.functions() {
            for leaf in leaves_of_callee(callee)? {
                if !from_callees.contains(leaf) {
                    from_callees.push(leaf.clone());
                }
            }
        }
        own.extend(from_callees.iter().cloned().map(Leaf::External));
        callee_leaves.push(from_callees);
        leaves.push(own);
    }
    Ok((leaves, callee_leaves))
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

    /// The plan of `function`, whose ops depend on `op_leaves` from outside
    /// them, `callee_leaves` of it through the functions they call.
    fn new(
        function: &Function,
        op_leaves: &[HashSet<Leaf>],
        callee_leaves: Vec<Vec<ExternalLeaf>>,
        calls_job_functions: Vec<bool>,
        calls_at_load: Vec<CallsAtLoad>,
    ) -> Self {
        let count = function.operations.len();
        let mut is_root: Vec<bool> = function.operations.iter().map(Operation::is_sink).collect();
        if let Some(OutputPinRef::Operation { op, .. }) = function.output_pin() {
            is_root[op.0] = true;
        }
        let reachable = reachable_ops(function, &is_root);
        let reachable_in_render = {
            let mut is_output = vec![false; count];
            if let Some(OutputPinRef::Operation { op, .. }) = function.output_pin() {
                is_output[op.0] = true;
            }
            reachable_ops(function, &is_output)
        };
        let (consumers, output_last_reader) = readers(function, &reachable);
        let publishes = publishing_ops(function, &reachable, &is_root, &consumers, op_leaves);
        let handed_over = handed_over_outputs(function, output_last_reader, &is_root, &publishes);
        let operands: Vec<Vec<OpIndex>> = function
            .operations
            .iter()
            .map(Operation::input_operations)
            .collect();
        Self {
            reads_files: file_reading_ops(function, &operands),
            operands,
            reachable_in_step: reachable,
            reachable_in_render,
            is_root,
            publishes,
            last_reader: last_readers(&consumers),
            handed_over,
            callee_leaves,
            calls_job_functions,
            calls_at_load,
        }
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

/// `ExecutionPlan::publishes`: a root's output, a job's - slow to compute
/// again, and what stands in for the op while its next job runs is found
/// there - and one a consumer re-reads while it stays valid, its key moving
/// with fewer leaves than the consumer's.
fn publishing_ops(
    function: &Function,
    reachable: &[bool],
    is_root: &[bool],
    consumers: &[Vec<OpIndex>],
    op_leaves: &[HashSet<Leaf>],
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
                    || consumers[index]
                        .iter()
                        .any(|consumer| !op_leaves[consumer.0].is_subset(&op_leaves[index])))
        })
        .collect()
}

/// `ExecutionPlan::handed_over`. To the last reader in a step's order,
/// whatever the number of readers: a render runs a subset of the step's ops
/// in the same order, so when it runs that reader, no op reading the output
/// runs after it either. A reader taking it on one pin while another pin
/// reads it would write what it reads, so it must read it on one pin.
fn handed_over_outputs(
    function: &Function,
    output_last_reader: ReaderOfOutput,
    is_root: &[bool],
    publishes: &[bool],
) -> ReaderOfOutput {
    output_last_reader
        .into_iter()
        .filter(|&((op, output), reader)| {
            let reading_pins = function.operations[reader.0]
                .inputs()
                .into_iter()
                .filter(|&from| from == OutputPinRef::Operation { op, output })
                .count();
            !is_root[op.0] && !publishes[op.0] && reading_pins == 1
        })
        .collect()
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
