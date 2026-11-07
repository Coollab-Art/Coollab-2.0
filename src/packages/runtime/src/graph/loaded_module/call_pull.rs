use super::loaded_function::LoadedFunction;
use super::state::{CallMemory, CallPath, SimulationState};
use super::{CallOutput, CallScope, LoadedModule};
use crate::graph::key_pass::{KeyContext, op_key, with_callee_leaves};
use crate::prelude::*;
use std::collections::HashSet;

/// One pull of one call: its keys and its transients, which live only as
/// long as the pull.
pub(super) struct CallPull<'a> {
    pub(super) function: &'a LoadedFunction,
    pub(super) path: CallPath,
    pub(super) arguments: &'a [KeyedData],
    pub(super) memory: CallMemory,
    /// This pull's outputs that are not kept past it, held until their last
    /// reader ran.
    pub(super) transients: HashMap<OpIndex, Arc<KeyedOutputs>>,
    /// This pull's keys; `None` for an op that is unreachable, or that the
    /// warm-up left cold.
    pub(super) keys: Vec<Option<Key>>,
}

impl CallPull<'_> {
    pub(super) fn run(
        &mut self,
        module: &LoadedModule,
        state: &mut SimulationState,
        shared: &mut SharedContext<'_>,
        previous_keys: &[Option<Key>],
    ) -> Result<()> {
        let function = self.function;
        let plan = &function.plan;
        self.compute_keys(|op| plan.reachable[op.0], state.instance, shared)?;
        for (index, key) in self.keys.clone().into_iter().enumerate() {
            let (Some(key), true) = (key, plan.publishes[index]) else {
                continue;
            };
            if plan.is_root[index] {
                let root = OpIndex(index);
                match shared.store.get(key) {
                    Some(published) => self.adopt_published_root(root, published),
                    None => self.publish_root_once_stable(root, key, previous_keys, shared.frame),
                }
            } else {
                // What this simulation uses stays in the store, read this
                // pull or not: an op upstream of a hit is never asked for.
                shared.store.touch(key);
            }
        }

        let runs = self.ops_to_run(|op| plan.is_root[op.0], shared.store);
        let operations = &function.function.operations;
        let result = (|| {
            for (index, &runs) in runs.iter().enumerate() {
                let (Some(key), true) = (self.keys[index], runs) else {
                    continue;
                };
                let op = OpIndex(index);
                let outputs = self.execute_op(module, state, op, key, shared)?;
                // Kept for later pulls only when its key held still: one
                // that changes every pull would fill the store with outputs
                // nobody asks for again.
                if plan.publishes[index] && previous_keys[index] == Some(key) {
                    shared.frame.publish_on_submit(outputs);
                }
                for operand in operations[index].input_operations() {
                    if plan.last_reader[operand.0] == Some(op) {
                        self.transients.remove(&operand);
                    }
                }
            }
            Ok(())
        })();
        // What a reader that did not run left behind.
        self.transients.clear();
        result
    }

    /// The key of every op `include` accepts, in index order: an operand's
    /// key is there before its consumer's.
    pub(super) fn compute_keys(
        &mut self,
        include: impl Fn(OpIndex) -> bool,
        instance: u64,
        shared: &SharedContext<'_>,
    ) -> Result<()> {
        let function = self.function;
        for (index, operation) in function.function.operations.iter().enumerate() {
            let op = OpIndex(index);
            if !include(op) {
                continue;
            }
            let key = {
                let ctx = self.key_context(instance, shared);
                op_key(op, operation, &ctx).and_then(|key| {
                    with_callee_leaves(key, &function.plan.callee_leaves[index], &ctx)
                })
            }
            .with_context(|| format!("Operation \"{}\" failed", operation.display_label()))?;
            self.keys[index] = Some(key);
        }
        Ok(())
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

    /// Publishes the root's own output once its key held still: a root
    /// does not run while its output is at hand, so its execution alone
    /// would never publish it.
    fn publish_root_once_stable(
        &self,
        root: OpIndex,
        key: Key,
        previous_keys: &[Option<Key>],
        frame: &mut FrameEncoder,
    ) {
        if let Some(own) = &self.memory.root_outputs[root.0]
            && own.key == key
            && previous_keys[root.0] == Some(key)
        {
            frame.publish_on_submit(own.clone());
        }
    }

    /// Which ops run: a `wanted` op whose output is not at hand, then each
    /// operand of something that runs whose output is not at hand either.
    /// A consumer comes after its operands, so one walk back from the end
    /// decides it; an output at hand cuts its whole upstream.
    pub(super) fn ops_to_run(
        &self,
        wanted: impl Fn(OpIndex) -> bool,
        store: &CacheStore,
    ) -> Vec<bool> {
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
            if !runs[index] {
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

    /// Whether `op`'s output under `key` is at hand: a root's last output, or
    /// a published entry of the store.
    fn has_output(&self, op: OpIndex, key: Key, store: &CacheStore) -> bool {
        self.memory.root_outputs[op.0]
            .as_ref()
            .is_some_and(|outputs| outputs.key == key)
            || (self.function.plan.publishes[op.0] && store.get(key).is_some())
    }

    fn inputs<'b>(&'b self, store: &'b CacheStore) -> OpInputs<'b> {
        OpInputs {
            transients: &self.transients,
            root_outputs: &self.memory.root_outputs,
            store,
            keys: &self.keys,
            sources: &self.function.function.sources,
            constant_keys: &self.function.constant_keys,
            arguments: self.arguments,
        }
    }

    fn key_context<'b>(&'b self, instance: u64, shared: &'b SharedContext<'_>) -> KeyContext<'b> {
        KeyContext {
            inputs: self.inputs(shared.store),
            config_keys: &self.function.config_keys,
            instance,
            pull: shared.pull,
            variables: shared.variables,
            render_size: shared.render_size,
            audio_capture: shared.audio_capture,
            files_root: shared.files_root,
        }
    }

    /// Runs one op and keeps its outputs under `key` - as the call's root, or
    /// as a transient until its last reader - and returns them, for the
    /// caller to publish. Its operands' outputs must be at hand. What
    /// degrades them comes along: the op's own warnings, its calls' and its
    /// operands'.
    pub(super) fn execute_op(
        &mut self,
        module: &LoadedModule,
        state: &mut SimulationState,
        op: OpIndex,
        key: Key,
        shared: &mut SharedContext<'_>,
    ) -> Result<Arc<KeyedOutputs>> {
        let function = self.function;
        let operation = &function.function.operations[op.0];
        let (outputs, mut warnings) = {
            let inputs = self.inputs(shared.store);
            let scope = CallScope {
                module,
                state: &mut *state,
                path: self.path,
                op,
            };
            let mut ctx = GpuContext::new(shared.reborrow(), scope, inputs, key);
            let outputs = operation
                .execute(&mut ctx)
                .with_context(|| format!("Operation \"{}\" failed", operation.display_label()))?;
            (outputs, ctx.take_warnings())
        };
        {
            let inputs = self.inputs(shared.store);
            for operand in operation.input_operations() {
                warnings.extend(inputs.operation_outputs(operand)?.warnings.iter().cloned());
            }
        }
        let outputs = Arc::new(KeyedOutputs {
            key,
            outputs,
            warnings: deduplicated(warnings),
        });
        if function.plan.is_root[op.0] {
            self.memory.root_outputs[op.0] = Some(outputs.clone());
        } else {
            // Read from here this pull even when it is published: the store
            // may not take it.
            self.transients.insert(op, outputs.clone());
        }
        state.executed.push((self.path, op));
        Ok(outputs)
    }

    /// The call's output, with its key and what degrades it: an op's, or a
    /// source's - an argument passed through, a constant.
    pub(super) fn output(&self, shared: &SharedContext<'_>) -> Result<Option<CallOutput>> {
        let Some(output) = self.function.function.output else {
            return Ok(None);
        };
        Ok(match output {
            OutputPinRef::Operation { op, output } => {
                let Some(outputs) = &self.memory.root_outputs[op.0] else {
                    return Ok(None);
                };
                let data = outputs
                    .outputs
                    .get(output)
                    .internal_context("the output op has no such output (compiler bug)")?
                    .clone();
                Some(CallOutput {
                    data: KeyedData {
                        key: Key::of(&(outputs.key, output)),
                        data,
                    },
                    warnings: outputs.warnings.clone(),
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
                })
            }
        })
    }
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
