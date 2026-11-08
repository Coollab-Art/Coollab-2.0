use super::LoadedModule;
use super::call_pull::CallPull;
use super::state::{CallMemory, CallPath, SimulationState, StateAccess};
use crate::graph::key_pass::{Leaf, key_kind};
use crate::operations::FunctionId;
use crate::prelude::*;
use std::collections::HashSet;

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
    /// folds into its key.
    pub(super) leaves: Vec<Leaf>,
}

/// What `LoadedModule::load` derives from a function, so a pull only reads
/// it: which ops a pull may run, which outputs may outlive it, and when the
/// others are dropped. The runtime computes it rather than trusting the
/// module: a wrong answer here frees a texture something still reads.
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
    /// The consumer with the highest index: after it ran, an unpublished
    /// output is dropped and its memory free for the next op.
    pub(super) last_reader: Vec<Option<OpIndex>>,
    /// The op reads a file, or is downstream of one that does: its result
    /// can fail for a reason that comes and goes - a missing file, in a
    /// scene not shown - so a warm-up failure is left for the frame that
    /// needs it.
    pub(super) reads_files: Vec<bool>,
    /// What the functions each op calls read from outside their arguments,
    /// which the op's key folds in: its own inputs do not show it.
    pub(super) callee_leaves: Vec<Vec<Leaf>>,
}

impl LoadedFunction {
    /// `function` planned; `callee_leaves` says what each function it calls
    /// reads from outside its arguments.
    pub(super) fn new<'a>(
        function: Arc<Function>,
        callee_leaves: impl Fn(FunctionId) -> Result<&'a [Leaf]>,
    ) -> Result<Self> {
        verify_operand_order(&function)?;
        for operation in &function.operations {
            operation.verify_supported()?;
        }
        let config_keys = function.operations.iter().map(Key::of).collect();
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
        let (plan, leaves) = ExecutionPlan::new(&function, callee_leaves)?;
        Ok(Self {
            plan,
            leaves,
            function,
            config_keys,
            constant_keys,
        })
    }

    /// The warm-up of this function's ops of constant inputs, into the
    /// module's warm-up frame (`LoadedModule::warm_up`).
    pub(super) fn warm_up(
        &self,
        module: &LoadedModule,
        state: &mut SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let warmable = warmable_ops(&self.function);
        if !warmable.iter().any(|&warmable| warmable) {
            return Ok(());
        }
        let op_count = self.function.operations.len();
        let mut pull = CallPull {
            function: self,
            path: CallPath::entry(),
            arguments: &[],
            memory: CallMemory::new(op_count),
            transients: HashMap::new(),
            keys: vec![None; op_count],
            asked_before: vec![false; op_count],
        };
        pull.compute_keys(
            |op| warmable[op.0] && self.plan.reachable_in_step[op.0],
            state,
            shared,
        )?;
        let runs = pull.ops_to_run(
            |op| self.plan.publishes[op.0] || self.plan.is_root[op.0],
            shared.store,
        );
        for (index, &runs) in runs.iter().enumerate() {
            let (Some(key), true) = (pull.keys[index], runs) else {
                continue;
            };
            // An operand whose warm-up failed was left cold: so is this.
            if self.function.operations[index]
                .input_operations()
                .iter()
                .any(|operand| pull.keys[operand.0].is_none())
            {
                pull.keys[index] = None;
                continue;
            }
            let state = StateAccess::Step(&mut *state);
            match pull.execute_op(module, state, OpIndex(index), key, shared) {
                // Without asking whether its key was asked for before: a
                // warmed op's inputs are constants, so its key cannot move.
                Ok(outputs) if self.plan.publishes[index] => {
                    shared.frame.publish_on_submit(outputs);
                }
                Ok(_) => {}
                // Left cold: the frame that needs it runs it, and reports it.
                Err(_) if self.plan.reads_files[index] => pull.keys[index] = None,
                Err(error) => return Err(error),
            }
        }
        Ok(())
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

impl ExecutionPlan {
    /// The plan of `function`, and what it reads from outside its
    /// arguments.
    fn new<'a>(
        function: &Function,
        callee_leaves: impl Fn(FunctionId) -> Result<&'a [Leaf]>,
    ) -> Result<(Self, Vec<Leaf>)> {
        let count = function.operations.len();
        let mut is_root: Vec<bool> = function.operations.iter().map(Operation::is_sink).collect();
        if let Some(OutputPinRef::Operation { op, .. }) = function.output {
            is_root[op.0] = true;
        }
        let reachable = reachable_ops(function, &is_root);
        let reachable_in_render = {
            let mut is_output = vec![false; count];
            if let Some(OutputPinRef::Operation { op, .. }) = function.output {
                is_output[op.0] = true;
            }
            reachable_ops(function, &is_output)
        };
        let mut callees_of_op: Vec<Vec<Leaf>> = Vec::with_capacity(count);
        // In index order, so an op's operands are done before it.
        let mut leaves: Vec<HashSet<Leaf>> = Vec::with_capacity(count);
        for operation in &function.operations {
            let mut own: HashSet<Leaf> = key_kind(operation).leaf().into_iter().collect();
            for from in operation.inputs() {
                match from {
                    OutputPinRef::Operation { op, .. } => own.extend(leaves[op.0].iter().cloned()),
                    OutputPinRef::Source(source) => {
                        own.extend(source_leaf(&function.sources[source.0]))
                    }
                }
            }
            let mut from_callees = Vec::new();
            for callee in operation.called_functions() {
                for leaf in callee_leaves(callee)? {
                    if !from_callees.contains(leaf) {
                        from_callees.push(leaf.clone());
                    }
                }
            }
            own.extend(from_callees.iter().cloned());
            callees_of_op.push(from_callees);
            leaves.push(own);
        }
        let mut consumers: Vec<Vec<OpIndex>> = vec![Vec::new(); count];
        for (index, operation) in function.operations.iter().enumerate() {
            if reachable[index] {
                for operand in operation.input_operations() {
                    consumers[operand.0].push(OpIndex(index));
                }
            }
        }
        let publishes = (0..count)
            .map(|index| {
                reachable[index]
                    && !function.operations[index].is_sink()
                    && !function.operations[index].is_callee_output()
                    && (is_root[index]
                        || consumers[index]
                            .iter()
                            .any(|consumer| !leaves[consumer.0].is_subset(&leaves[index])))
            })
            .collect();
        let last_reader = consumers
            .iter()
            .map(|consumers| {
                consumers
                    .iter()
                    .map(|consumer| consumer.0)
                    .max()
                    .map(OpIndex)
            })
            .collect();
        // In index order, so an op's operands are done before it.
        let mut reads_files = vec![false; count];
        for (index, operation) in function.operations.iter().enumerate() {
            reads_files[index] = matches!(operation, Operation::LoadFile(_))
                || operation
                    .input_operations()
                    .iter()
                    .any(|operand| reads_files[operand.0]);
        }
        // What the function reads from outside: every reachable op's, and a
        // source it returns as is, but its arguments, which its callers key
        // themselves.
        let output_leaf = match function.output {
            Some(OutputPinRef::Source(source)) => source_leaf(&function.sources[source.0]),
            Some(OutputPinRef::Operation { .. }) | None => None,
        };
        let mut function_leaves = Vec::new();
        let reachable_leaves = leaves
            .iter()
            .enumerate()
            .filter(|(index, _)| reachable[*index])
            .flat_map(|(_, op_leaves)| op_leaves.iter());
        for leaf in reachable_leaves.chain(output_leaf.as_ref()) {
            if !matches!(leaf, Leaf::Argument(_)) && !function_leaves.contains(leaf) {
                function_leaves.push(leaf.clone());
            }
        }
        // Hashed in this order into the callers' keys: it must not depend on
        // a set's iteration order.
        function_leaves.sort_by_key(|leaf| format!("{leaf:?}"));
        Ok((
            Self {
                reachable_in_step: reachable,
                reachable_in_render,
                is_root,
                publishes,
                last_reader,
                reads_files,
                callee_leaves: callees_of_op,
            },
            function_leaves,
        ))
    }
}

fn source_leaf(source: &Source) -> Option<Leaf> {
    match source {
        Source::Constant(_) => None,
        Source::Variable(id) => Some(Leaf::Variable(id.clone())),
        Source::RenderSize => Some(Leaf::RenderSize),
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
    if let Some(output) = function.output {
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
