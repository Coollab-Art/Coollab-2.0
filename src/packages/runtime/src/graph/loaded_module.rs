use crate::gpu::frame_encoder::STAGING_CHUNK_SIZE;
use crate::graph::key_pass::{KeyContext, Leaf, key_kind, op_key, with_callee_leaves};
use crate::operations::{FunctionId, Module, SwitcherState};
use crate::prelude::*;
use std::any::Any;
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use variables::prelude::Blackboard;
use wgpu::util::StagingBelt;

/// What instantiating a module needs: the device it builds for, the store
/// its warm-up publishes into, and the files root a relative path reads
/// under.
pub(crate) struct InstantiationContext<'a> {
    pub gpu: &'a GpuDevice,
    pub store: &'a CacheStore,
    pub files_root: Option<&'a Path>,
}

/// A `Module` ready to run: each function planned, its constant ops warmed.
/// A pull of a function computes every reachable op's key, then runs, in
/// index order, the ones whose output is not at hand - operands come before
/// their consumers, which loading verifies. An output a later pull can reuse
/// is published in the `CacheStore`, where any pull of any simulation finds
/// it by key; the others are dropped after their last reader. An op nobody
/// reaches from the output or a sink never runs. A call pulls the function
/// it calls, the same way. See `85-IrGraph and OpList.md`,
/// `graph/key_pass.rs`, `218-Keys and Pull Execution.md`, `219-Cache
/// Store.md` and `222-Flat Module.md`.
#[derive(Debug)]
pub struct LoadedModule {
    module: Arc<Module>,
    functions: HashMap<FunctionId, LoadedFunction>,
    /// The ops the warm-up ran, by function: what a test checks the warm-up
    /// against.
    // TODO(Runtime) A debug window listing them is the viewer `Debug
    // Option.md` wants for the executor, with `SimulationState::executed`.
    warmed: Vec<(FunctionId, OpIndex)>,
}

#[derive(Debug)]
struct LoadedFunction {
    function: Arc<Function>,
    /// Each op's configuration key, computed once.
    config_keys: Vec<Key>,
    /// Each `Source::Constant`'s key, computed once; `None` for other sources.
    constant_keys: Vec<Option<Key>>,
    plan: ExecutionPlan,
    /// What the function reads from outside its arguments - variables, the
    /// render size, files - its callees' included: what an op calling it
    /// folds into its key.
    leaves: Vec<Leaf>,
}

/// Where a call is, from the entry function: a hash chain of the call sites
/// that led to it. What a call's state is kept under, so the same function
/// called from two places keeps two states.
// TODO(Runtime) A call site is its op's index and a slot in the op, which a
// recompile may move: state carried over across recompiles needs the
// authored node's id instead (`222-Flat Module.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CallPath(Key);

impl CallPath {
    pub(crate) fn entry() -> Self {
        Self(Key::of(&"entry"))
    }

    /// The path of the `slot`-th call `op` makes (a switcher's scene, a
    /// per-channel body's channel).
    pub(crate) fn child(self, op: OpIndex, slot: usize) -> Self {
        Self(Key::of(&(self.0, op.0, slot)))
    }
}

/// What a simulation keeps between pulls: per call, its roots' last outputs
/// and keys; its frame-history rings; its switchers' selection; what its ops
/// keep between frames.
#[derive(Debug)]
pub(crate) struct SimulationState {
    /// This simulation among all the runtime's: what a file read with no
    /// content hash keys itself on (`KeyKind::UnhashedFile`).
    pub instance: u64,
    calls: HashMap<CallPath, CallMemory>,
    pub frame_histories: FrameHistoryStore,
    // HACK(Switcher) The switcher keeps a state of its own until PinSemantic
    // redesigns it (`222-Flat Module.md`).
    pub switchers: HashMap<(CallPath, OpIndex), SwitcherState>,
    /// What an op keeps between frames that is no output - a video
    /// decoder's cursor - per call and op.
    pub op_states: HashMap<(CallPath, OpIndex), Box<dyn Any + Send>>,
    /// The ops that ran in the last pull of the entry, calls included.
    // TODO(Runtime) A debug window listing them is the viewer `Debug Option.md`
    // wants for the executor, built the first time someone needs to see it.
    executed: Vec<(CallPath, OpIndex)>,
}

impl SimulationState {
    pub fn new() -> Self {
        static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(0);
        Self {
            instance: NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed),
            calls: HashMap::new(),
            frame_histories: FrameHistoryStore::default(),
            switchers: HashMap::new(),
            op_states: HashMap::new(),
            executed: Vec::new(),
        }
    }

    pub fn begin_pull(&mut self) {
        self.executed.clear();
    }

    /// The ops of the entry function that ran in the last pull.
    #[cfg(test)]
    pub fn executed_ops(&self) -> Vec<OpIndex> {
        self.executed
            .iter()
            .filter(|(path, _)| *path == CallPath::entry())
            .map(|(_, op)| *op)
            .collect()
    }
}

/// What a call keeps between pulls.
#[derive(Debug)]
struct CallMemory {
    /// The last outputs of the output op and of the sinks. The output op's
    /// is what the call returns; a sink's proves its effect - writing this
    /// simulation's ring - happened under its key, which a store entry,
    /// written by any simulation, cannot.
    root_outputs: Vec<Option<Arc<KeyedOutputs>>>,
    /// The last pull's keys: an output is published only when its key is
    /// the same as last pull's, since a key that changes every pull is never
    /// asked for again.
    previous_keys: Vec<Option<Key>>,
}

impl CallMemory {
    fn new(op_count: usize) -> Self {
        Self {
            root_outputs: vec![None; op_count],
            previous_keys: vec![None; op_count],
        }
    }
}

/// What a call returned: its output, keyed, and what degrades it.
#[derive(Debug, Clone)]
pub(crate) struct CallOutput {
    pub data: KeyedData,
    pub warnings: Vec<Error>,
}

/// What `LoadedModule::load` derives from a function, so a pull only reads
/// it: which ops a pull may run, which outputs may outlive it, and when the
/// others are dropped. The runtime computes it rather than trusting the
/// module: a wrong answer here frees a texture something still reads.
#[derive(Debug)]
struct ExecutionPlan {
    /// The output or a sink depends on the op.
    reachable: Vec<bool>,
    /// The output op, or a sink.
    is_root: Vec<bool>,
    /// The op's output may be kept in the store: the function's output, or
    /// one a consumer re-reads while it stays valid. Never a sink
    /// (`219-Cache Store.md`).
    publishes: Vec<bool>,
    /// The consumer with the highest index: after it ran, an unpublished
    /// output is dropped and its memory free for the next op.
    last_reader: Vec<Option<OpIndex>>,
    /// The op reads a file, or is downstream of one that does: its result
    /// can fail for a reason that comes and goes - a missing file, in a
    /// scene not shown - so a warm-up failure is left for the frame that
    /// needs it.
    reads_files: Vec<bool>,
    /// What the functions each op calls read from outside their arguments,
    /// which the op's key folds in: its own inputs do not show it.
    callee_leaves: Vec<Vec<Leaf>>,
}

/// One pull of one call: its keys and its transients, which live only as
/// long as the pull.
struct CallPull<'a> {
    function: &'a LoadedFunction,
    path: CallPath,
    arguments: &'a [KeyedData],
    memory: CallMemory,
    /// This pull's outputs that are not kept past it, held until their last
    /// reader ran.
    transients: HashMap<OpIndex, Arc<KeyedOutputs>>,
    /// This pull's keys; `None` for an op that is unreachable, or that the
    /// warm-up left cold.
    keys: Vec<Option<Key>>,
}

impl LoadedModule {
    pub(crate) fn load(context: &InstantiationContext, module: Arc<Module>) -> Result<Self> {
        let mut functions = HashMap::new();
        for (id, _) in module.functions() {
            load_function(&module, id, &mut functions)?;
        }
        let mut loaded = Self {
            module,
            functions,
            warmed: Vec::new(),
        };
        loaded.warmed = loaded.warm_up(context)?;
        Ok(loaded)
    }

    pub fn module(&self) -> &Arc<Module> {
        &self.module
    }

    /// The ops of the entry function the warm-up ran.
    #[cfg(test)]
    pub(crate) fn warmed_ops(&self) -> Vec<OpIndex> {
        self.warmed
            .iter()
            .filter(|(function, _)| *function == self.module.entry())
            .map(|(_, op)| *op)
            .collect()
    }

    fn function(&self, id: FunctionId) -> Result<&LoadedFunction> {
        self.functions
            .get(&id)
            .ok_or_else(|| internal_error!("the module has no function {id:?}"))
    }

    /// Runs, in one frame, every function's ops of constant inputs
    /// (`is_warmable`) whose output is kept, published or a root, and not
    /// already in the store, with the operands they need. The first render
    /// finds them done, and the slow ones (a shader compile, 100 ms+ for a
    /// big graph and seconds through DX12's compiler, a file read, an image
    /// decode) happen where the module is loaded. What another simulation
    /// already published is not run again. See the vault's `Graph
    /// Warm-Up.md`, `217-Instantiation Off the UI Thread.md` and `219-Cache
    /// Store.md`.
    fn warm_up(&self, context: &InstantiationContext) -> Result<Vec<(FunctionId, OpIndex)>> {
        // These ops read nothing a frame provides: no variables, no render
        // size, no state.
        let no_variables = Blackboard::default();
        let mut state = SimulationState::new();
        let gpu = context.gpu;
        let mut frame = FrameEncoder::new(
            gpu.clone(),
            StagingBelt::new(gpu.device.clone(), STAGING_CHUNK_SIZE),
            context.store.clone(),
        );
        let mut shared = SharedContext {
            gpu,
            pull: PullId::default(),
            variables: &no_variables,
            render_size: None,
            frame: &mut frame,
            store: context.store,
            audio_capture: None,
            files_root: context.files_root,
        };
        let mut warmed = Vec::new();
        let result = (|| -> Result<()> {
            for (&id, function) in &self.functions {
                state.executed.clear();
                function.warm_up(self, &mut state, &mut shared)?;
                warmed.extend(state.executed.iter().map(|(_, op)| (id, *op)));
            }
            Ok(())
        })();
        let flushed = frame.flush();
        result?;
        flushed?;
        Ok(warmed)
    }

    /// One pull of the entry function.
    pub(crate) fn pull_entry(
        &self,
        state: &mut SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> Result<Option<CallOutput>> {
        state.begin_pull();
        self.pull(state, self.module.entry(), CallPath::entry(), &[], shared)
    }

    /// One pull of `function`, called at `path` with `arguments` - what its
    /// `GraphInput` sources read (the entry passes `&[]`; a `PerChannel` the
    /// channel buffer; a transition its two images and the progress).
    /// Computes every reachable op's key, then runs the ops whose output is
    /// not at hand, in index order.
    pub(crate) fn pull(
        &self,
        state: &mut SimulationState,
        function: FunctionId,
        path: CallPath,
        arguments: &[KeyedData],
        shared: &mut SharedContext<'_>,
    ) -> Result<Option<CallOutput>> {
        let function = self.function(function)?;
        let op_count = function.function.operations.len();
        let mut memory = state
            .calls
            .remove(&path)
            .unwrap_or_else(|| CallMemory::new(op_count));
        let previous_keys = std::mem::replace(&mut memory.previous_keys, vec![None; op_count]);
        let mut pull = CallPull {
            function,
            path,
            arguments,
            memory,
            transients: HashMap::new(),
            keys: vec![None; op_count],
        };
        let result = pull.run(self, state, shared, &previous_keys);
        pull.memory.previous_keys = pull.keys.clone();
        let output = pull.output(shared);
        state.calls.insert(path, pull.memory);
        result?;
        output
    }
}

/// Loads `id`, after every function it calls: a caller's plan folds in
/// what its callees read.
fn load_function(
    module: &Module,
    id: FunctionId,
    loaded: &mut HashMap<FunctionId, LoadedFunction>,
) -> Result<()> {
    if loaded.contains_key(&id) {
        return Ok(());
    }
    let function = module.function(id)?.clone();
    for callee in function
        .operations
        .iter()
        .flat_map(Operation::called_functions)
    {
        load_function(module, callee, loaded)?;
    }
    let function = LoadedFunction::new(function, |callee| {
        loaded
            .get(&callee)
            .map(|callee| callee.leaves.as_slice())
            .internal_context("a callee was loaded after its caller")
    })?;
    loaded.insert(id, function);
    Ok(())
}

impl CallPull<'_> {
    fn run(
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
    fn compute_keys(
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
    fn ops_to_run(&self, wanted: impl Fn(OpIndex) -> bool, store: &CacheStore) -> Vec<bool> {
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
    fn execute_op(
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
    fn output(&self, shared: &SharedContext<'_>) -> Result<Option<CallOutput>> {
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

/// What an op running inside a call reaches of its simulation: the module
/// to call into, and the state kept under its call path.
pub struct CallScope<'a> {
    pub(crate) module: &'a LoadedModule,
    pub(crate) state: &'a mut SimulationState,
    pub(crate) path: CallPath,
    pub(crate) op: OpIndex,
}

impl LoadedFunction {
    /// `function` planned; `callee_leaves` says what each function it calls
    /// reads from outside its arguments.
    fn new<'a>(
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
    fn warm_up(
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
        };
        pull.compute_keys(
            |op| warmable[op.0] && self.plan.reachable[op.0],
            state.instance,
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
            match pull.execute_op(module, state, OpIndex(index), key, shared) {
                // Without the held-still check: a warmed op's inputs are
                // constants, so its key cannot move.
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
                    // A key unique to its pull is never asked for again.
                    && !leaves[index].contains(&Leaf::Pull)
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
                reachable,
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
        Source::GraphInput { slot } => Some(Leaf::Argument(*slot)),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::input_pin::InputPin;
    use crate::operations::{
        OpAudioVolume, OpDecodeImage, OpFlatColorImage, OpImageSize, OpLoadFile, OpSwitcher,
    };
    use crate::operations::{OpShaderModule, ShaderLanguage, ShaderStage};
    use crate::{Runtime, Simulation, register_system_variables};
    use std::time::Duration;
    use values::prelude::*;
    use variables::prelude::*;

    fn shader_module_function(code: &str) -> Function {
        Function {
            operations: vec![Operation::ShaderModule(OpShaderModule {
                label: None,
                code: code.to_owned(),
                language: ShaderLanguage::Wgsl,
                stage: ShaderStage::Fragment,
                entry_point: "main".to_owned(),
            })],
            sources: vec![],
            output: Some(output_of(0)),
            variables: vec![],
        }
    }

    /// A module of `entry` alone.
    fn module_of(entry: Function) -> Arc<Module> {
        Arc::new(ModuleBuilder::new().finish(entry).unwrap())
    }

    /// A module of `entry` alone, loaded against a store of its own.
    fn loaded_module_of(runtime: &Runtime, entry: Function) -> Result<LoadedModule> {
        LoadedModule::load(
            &InstantiationContext {
                gpu: runtime.gpu(),
                store: &CacheStore::default(),
                files_root: None,
            },
            Arc::new(ModuleBuilder::new().finish(entry)?),
        )
    }

    impl LoadedModule {
        fn entry_plan(&self) -> &ExecutionPlan {
            &self.functions[&self.module.entry()].plan
        }
    }

    #[test]
    fn a_constant_shader_module_is_warmed_at_load() {
        let runtime = Runtime::new_headless().unwrap();
        let loaded = loaded_module_of(
            &runtime,
            shader_module_function(
                "@fragment fn main() -> @location(0) vec4f { return vec4f(1.0); }",
            ),
        )
        .unwrap();
        assert_eq!(loaded.warmed_ops(), [OpIndex(0)]);
    }

    #[test]
    fn a_shader_the_gpu_rejects_fails_instantiate_on_a_worker_thread() {
        let runtime = Runtime::new_headless().unwrap();
        let handle = runtime.handle();
        let desc = shader_module_function("this is not WGSL");
        let instantiated = std::thread::spawn(move || handle.instantiate(module_of(desc)))
            .join()
            .unwrap();
        assert!(instantiated.is_err());
    }

    fn constant(sources: &mut Vec<Source>, value: Value) -> OutputPinRef {
        sources.push(Source::Constant(value));
        OutputPinRef::Source(SourceIndex(sources.len() - 1))
    }

    fn output_of(op: usize) -> OutputPinRef {
        OutputPinRef::Operation {
            op: OpIndex(op),
            output: 0,
        }
    }

    fn red() -> Value {
        Value::Color(ColorValue {
            r: 1.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        })
    }

    fn size() -> ImageSize {
        ImageSize::new(4, 4).unwrap()
    }

    fn flat_color(color: OutputPinRef, size: OutputPinRef) -> Operation {
        Operation::FlatColorImage(OpFlatColorImage {
            label: None,
            color: InputPin::new(color),
            size: InputPin::new(size),
        })
    }

    /// Steps and renders one frame; the ops that ran.
    fn frame(
        runtime: &mut Runtime,
        simulation: &mut Simulation,
        blackboard: &mut Blackboard,
    ) -> Vec<OpIndex> {
        simulation
            .step_by(blackboard, Duration::from_millis(16))
            .unwrap();
        runtime
            .render(simulation, blackboard, size())
            .unwrap()
            .unwrap();
        simulation.state.executed_ops()
    }

    fn blackboard() -> Blackboard {
        let mut blackboard = Blackboard::default();
        register_system_variables(&mut blackboard);
        blackboard
    }

    #[test]
    fn a_constant_graph_runs_at_instantiation_and_never_again() {
        let mut sources = Vec::new();
        let color = constant(&mut sources, red());
        let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
        let desc = Function {
            operations: vec![flat_color(color, size)],
            sources,
            output: Some(output_of(0)),
            variables: vec![],
        };
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime.instantiate(module_of(desc)).unwrap();
        assert_eq!(simulation.loaded.warmed_ops(), [OpIndex(0)]);
        let mut blackboard = blackboard();
        assert_eq!(frame(&mut runtime, &mut simulation, &mut blackboard), []);
        assert_eq!(frame(&mut runtime, &mut simulation, &mut blackboard), []);
    }

    /// `0` constant, `1` its size, `2` a color read from a variable at that
    /// size: `1` is warmed and published (`2` depends on the variable, which
    /// `1` does not), `0` is not (its only reader `1` re-runs only when `0`
    /// changes), and `2`, the output, is.
    fn constant_size_variable_color() -> Function {
        let mut sources = Vec::new();
        let color = constant(&mut sources, red());
        let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
        sources.push(Source::Variable(VariableId("tint".to_owned())));
        let tint = OutputPinRef::Source(SourceIndex(sources.len() - 1));
        Function {
            operations: vec![
                flat_color(color, size),
                Operation::ImageSize(OpImageSize {
                    label: None,
                    image: InputPin::new(output_of(0)),
                }),
                flat_color(tint, output_of(1)),
            ],
            sources,
            output: Some(output_of(2)),
            variables: vec![],
        }
    }

    #[test]
    fn an_output_is_published_when_a_reader_depends_on_more_than_it() {
        let runtime = Runtime::new_headless().unwrap();
        let loaded = loaded_module_of(&runtime, constant_size_variable_color()).unwrap();
        assert_eq!(loaded.entry_plan().publishes, [false, true, true]);
    }

    #[test]
    fn an_output_whose_readers_depend_on_nothing_more_stays_transient() {
        let mut sources = Vec::new();
        sources.push(Source::Variable(VariableId("tint".to_owned())));
        let tint = OutputPinRef::Source(SourceIndex(0));
        let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
        let color = constant(&mut sources, red());
        let desc = Function {
            operations: vec![
                flat_color(tint, size),
                Operation::ImageSize(OpImageSize {
                    label: None,
                    image: InputPin::new(output_of(0)),
                }),
                flat_color(color, output_of(1)),
            ],
            sources,
            output: Some(output_of(2)),
            variables: vec![],
        };
        let runtime = Runtime::new_headless().unwrap();
        let loaded = loaded_module_of(&runtime, desc).unwrap();
        assert_eq!(loaded.entry_plan().publishes, [false, false, true]);
    }

    /// The store is the runtime's: a second simulation of the same desc finds
    /// what the first warmed.
    #[test]
    fn a_second_simulation_of_a_module_warms_nothing() {
        let runtime = Runtime::new_headless().unwrap();
        let first = runtime
            .instantiate(module_of(constant_size_variable_color()))
            .unwrap();
        assert_eq!(first.loaded.warmed_ops(), [OpIndex(0), OpIndex(1)]);
        let second = runtime
            .instantiate(module_of(constant_size_variable_color()))
            .unwrap();
        assert_eq!(second.loaded.warmed_ops(), []);
    }

    /// The output is published once its key held still, so a recompile of
    /// the same code, or another simulation of it, reuses it.
    #[test]
    fn a_recompiled_function_runs_nothing_once_its_output_held_still() {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut blackboard = blackboard();
        blackboard.register(
            VariableId("tint".to_owned()),
            NamedVariable {
                name: "tint".to_owned(),
                value: ValueWithMetadata::Color(
                    ColorValue {
                        r: 0.0,
                        g: 1.0,
                        b: 0.0,
                        a: 1.0,
                    },
                    ColorMetadata::default(),
                ),
            },
        );
        let mut first = runtime
            .instantiate(module_of(constant_size_variable_color()))
            .unwrap();
        assert_eq!(
            frame(&mut runtime, &mut first, &mut blackboard),
            [OpIndex(2)]
        );
        assert_eq!(frame(&mut runtime, &mut first, &mut blackboard), []);
        let mut recompiled = runtime
            .instantiate(module_of(constant_size_variable_color()))
            .unwrap();
        assert_eq!(frame(&mut runtime, &mut recompiled, &mut blackboard), []);
    }

    #[test]
    fn a_variable_change_reruns_only_its_consumers() {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime
            .instantiate(module_of(constant_size_variable_color()))
            .unwrap();
        let mut blackboard = blackboard();
        blackboard.register(
            VariableId("tint".to_owned()),
            NamedVariable {
                name: "tint".to_owned(),
                value: ValueWithMetadata::Color(
                    ColorValue {
                        r: 0.0,
                        g: 1.0,
                        b: 0.0,
                        a: 1.0,
                    },
                    ColorMetadata::default(),
                ),
            },
        );
        assert_eq!(
            frame(&mut runtime, &mut simulation, &mut blackboard),
            [OpIndex(2)]
        );
        let ValueWithMetadata::Color(tint, _) = &mut blackboard
            .get_mut(VariableIdRef::new("tint"))
            .unwrap()
            .value
        else {
            panic!("the tint is a color");
        };
        tint.b = 1.0;
        assert_eq!(
            frame(&mut runtime, &mut simulation, &mut blackboard),
            [OpIndex(2)]
        );
    }

    /// One function - two switcher scenes with the same code - called from
    /// two places: each call keeps its own ring.
    #[test]
    fn the_same_function_called_from_two_places_keeps_two_rings() {
        let scene = {
            let mut sources = Vec::new();
            let color = constant(&mut sources, red());
            let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
            Function {
                operations: vec![
                    flat_color(color, size),
                    Operation::FrameHistoryWrite(OpFrameHistoryWrite {
                        history_id: FrameHistoryId(7),
                        max_frames_ago: 1,
                        image: InputPin::new(output_of(0)),
                    }),
                ],
                sources,
                output: Some(output_of(0)),
                variables: vec![],
            }
        };
        let mut scenes = ModuleBuilder::new();
        let scene = scenes.add(scene.clone()).unwrap();
        assert_eq!(scenes.add(scene_function_again()).unwrap(), scene);
        let mut sources = vec![Source::Variable(VariableId("scene".to_owned()))];
        let reset = constant(&mut sources, Value::Bool(BoolValue(false)));
        let desc = Function {
            operations: vec![Operation::Switcher(OpSwitcher {
                label: None,
                active_scene: InputPin::new(OutputPinRef::Source(SourceIndex(0))),
                reset_time_on_scene_change: InputPin::new(reset),
                scenes: vec![scene, scene],
                transition: None,
            })],
            sources,
            output: Some(output_of(0)),
            variables: vec![],
        };
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime
            .instantiate(Arc::new(scenes.finish(desc).unwrap()))
            .unwrap();
        let mut blackboard = blackboard();
        blackboard.register(
            VariableId("scene".to_owned()),
            NamedVariable {
                name: "scene".to_owned(),
                value: ValueWithMetadata::Int(IntValue(0), IntMetadata::default()),
            },
        );
        frame(&mut runtime, &mut simulation, &mut blackboard);
        let ValueWithMetadata::Int(selected, _) = &mut blackboard
            .get_mut(VariableIdRef::new("scene"))
            .unwrap()
            .value
        else {
            panic!("the scene is an int");
        };
        *selected = IntValue(1);
        frame(&mut runtime, &mut simulation, &mut blackboard);
        assert_eq!(simulation.state.frame_histories.ring_count(), 2);
    }

    /// The scene of `the_same_function_called_from_two_places_keeps_two_rings`,
    /// built anew: the same code is the same function.
    fn scene_function_again() -> Function {
        let mut sources = Vec::new();
        let color = constant(&mut sources, red());
        let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
        Function {
            operations: vec![
                flat_color(color, size),
                Operation::FrameHistoryWrite(OpFrameHistoryWrite {
                    history_id: FrameHistoryId(7),
                    max_frames_ago: 1,
                    image: InputPin::new(output_of(0)),
                }),
            ],
            sources,
            output: Some(output_of(0)),
            variables: vec![],
        }
    }

    /// Scene 1 loads a file that does not exist: were it pulled, the render
    /// would fail.
    #[test]
    fn an_unselected_switcher_scene_never_executes() {
        let scene_0 = {
            let mut sources = Vec::new();
            let color = constant(&mut sources, red());
            let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
            Function {
                operations: vec![flat_color(color, size)],
                sources,
                output: Some(output_of(0)),
                variables: vec![],
            }
        };
        let scene_1 = {
            let mut sources = Vec::new();
            let path = constant(
                &mut sources,
                Value::Path(PathValue::new("/this/file/does/not/exist.png")),
            );
            Function {
                operations: vec![
                    Operation::LoadFile(OpLoadFile {
                        label: None,
                        path: InputPin::new(path),
                        is_hot_reloaded: false,
                        content_hash: None,
                    }),
                    Operation::DecodeImage(OpDecodeImage {
                        label: None,
                        data: InputPin::new(output_of(0)),
                    }),
                ],
                sources,
                output: Some(output_of(1)),
                variables: vec![],
            }
        };
        let mut scenes = ModuleBuilder::new();
        let scenes_ids = vec![scenes.add(scene_0).unwrap(), scenes.add(scene_1).unwrap()];
        let mut sources = Vec::new();
        let active = constant(&mut sources, Value::Int(IntValue(0)));
        let reset = constant(&mut sources, Value::Bool(BoolValue(false)));
        let desc = Function {
            operations: vec![Operation::Switcher(OpSwitcher {
                label: None,
                active_scene: InputPin::new(active),
                reset_time_on_scene_change: InputPin::new(reset),
                scenes: scenes_ids,
                transition: None,
            })],
            sources,
            output: Some(output_of(0)),
            variables: vec![],
        };
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime
            .instantiate(Arc::new(scenes.finish(desc).unwrap()))
            .unwrap();
        let mut blackboard = blackboard();
        frame(&mut runtime, &mut simulation, &mut blackboard);
        frame(&mut runtime, &mut simulation, &mut blackboard);
    }

    /// This crate's manifest, read with `content_hash`.
    fn load_manifest(content_hash: Option<u64>) -> Arc<Module> {
        let mut sources = Vec::new();
        let path = constant(
            &mut sources,
            Value::Path(PathValue::new(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"),
            )),
        );
        module_of(Function {
            operations: vec![Operation::LoadFile(OpLoadFile {
                label: None,
                path: InputPin::new(path),
                is_hot_reloaded: false,
                content_hash,
            })],
            sources,
            output: Some(output_of(0)),
            variables: vec![],
        })
    }

    #[test]
    fn a_hashed_file_is_read_once_for_every_instance_and_again_when_its_hash_changes() {
        let runtime = Runtime::new_headless().unwrap();
        let warmed = |module| runtime.instantiate(module).unwrap().loaded.warmed_ops();
        assert_eq!(warmed(load_manifest(Some(1))), [OpIndex(0)]);
        assert_eq!(warmed(load_manifest(Some(1))), []);
        assert_eq!(warmed(load_manifest(Some(2))), [OpIndex(0)]);
        assert_eq!(warmed(load_manifest(None)), [OpIndex(0)]);
        assert_eq!(warmed(load_manifest(None)), [OpIndex(0)]);
    }

    #[test]
    fn a_forward_operand_reference_is_refused() {
        let mut sources = Vec::new();
        let color = constant(&mut sources, red());
        let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
        let desc = Function {
            operations: vec![
                Operation::ImageSize(OpImageSize {
                    label: None,
                    image: InputPin::new(output_of(1)),
                }),
                flat_color(color, size),
            ],
            sources,
            output: Some(output_of(0)),
            variables: vec![],
        };
        let runtime = Runtime::new_headless().unwrap();
        assert!(loaded_module_of(&runtime, desc).is_err());
    }

    /// A per-channel body reading a variable, which the op calling it does
    /// not see among its inputs: the variable moving still re-runs it. The
    /// body's output is the variable itself, a source.
    #[test]
    fn a_call_reruns_when_what_its_callee_reads_moves() {
        let mut functions = ModuleBuilder::new();
        let body = functions
            .add(Function {
                operations: vec![],
                sources: vec![
                    Source::GraphInput { slot: 0 },
                    Source::Variable(VariableId("gain".to_owned())),
                ],
                output: Some(OutputPinRef::Source(SourceIndex(1))),
                variables: vec![],
            })
            .unwrap();
        let entry = Function {
            operations: vec![Operation::PerChannel(OpPerChannel {
                label: None,
                audio: InputPin::new(OutputPinRef::Source(SourceIndex(0))),
                body,
            })],
            sources: vec![Source::GraphInput { slot: 0 }],
            output: Some(output_of(0)),
            variables: vec![],
        };
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let loaded = LoadedModule::load(
            &InstantiationContext {
                gpu: runtime.gpu(),
                store: &store,
                files_root: None,
            },
            Arc::new(functions.finish(entry).unwrap()),
        )
        .unwrap();
        let mut state = SimulationState::new();
        let mut blackboard = Blackboard::default();
        blackboard.register(
            VariableId("gain".to_owned()),
            NamedVariable {
                name: "gain".to_owned(),
                value: ValueWithMetadata::Float(FloatValue(0.5), FloatMetadata::default()),
            },
        );
        let audio = KeyedData {
            key: Key::of(&1u64),
            data: Data::MultiChannelBuffer(crate::audio::MultiChannelBufferData::new(vec![
                Arc::new(vec![0.0; 4]),
            ])),
        };
        let mut gain_out = |blackboard: &Blackboard| {
            let mut frame = FrameEncoder::new(
                runtime.gpu().clone(),
                StagingBelt::new(runtime.gpu().device.clone(), STAGING_CHUNK_SIZE),
                store.clone(),
            );
            let mut shared = SharedContext {
                gpu: runtime.gpu(),
                pull: PullId(1),
                variables: blackboard,
                render_size: None,
                frame: &mut frame,
                store: &store,
                audio_capture: None,
                files_root: None,
            };
            let output = loaded
                .pull(
                    &mut state,
                    loaded.module().entry(),
                    CallPath::entry(),
                    std::slice::from_ref(&audio),
                    &mut shared,
                )
                .unwrap()
                .unwrap();
            let Data::MultiChannelBuffer(channels) = output.data.data else {
                panic!("per-channel outputs channels");
            };
            channels.into_channels()[0][0]
        };
        assert_eq!(gain_out(&blackboard), 0.5);
        let ValueWithMetadata::Float(gain, _) = &mut blackboard
            .get_mut(VariableIdRef::new("gain"))
            .unwrap()
            .value
        else {
            panic!("the gain is a float");
        };
        gain.0 = 0.25;
        assert_eq!(gain_out(&blackboard), 0.25);
    }

    /// What `OpPerChannel` relies on: a function called with another
    /// argument recomputes, and with the same one again does nothing.
    #[test]
    fn a_call_with_another_argument_recomputes() {
        let desc = Function {
            operations: vec![Operation::AudioVolume(OpAudioVolume {
                label: None,
                audio: InputPin::new(OutputPinRef::Source(SourceIndex(0))),
            })],
            sources: vec![Source::GraphInput { slot: 0 }],
            output: Some(output_of(0)),
            variables: vec![],
        };
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let module = loaded_module_of(&runtime, desc).unwrap();
        let mut state = SimulationState::new();
        let no_variables = Blackboard::default();
        let mut frame = FrameEncoder::new(
            runtime.gpu().clone(),
            StagingBelt::new(runtime.gpu().device.clone(), STAGING_CHUNK_SIZE),
            store.clone(),
        );
        let mut shared = SharedContext {
            gpu: runtime.gpu(),
            pull: PullId(1),
            variables: &no_variables,
            render_size: None,
            frame: &mut frame,
            store: &store,
            audio_capture: None,
            files_root: None,
        };
        let argument = |samples: Vec<f32>, key: u64| KeyedData {
            key: Key::of(&key),
            data: Data::Buffer(Arc::new(samples)),
        };
        let mut call = |argument: KeyedData, state: &mut SimulationState| {
            state.begin_pull();
            module
                .pull(
                    state,
                    module.module().entry(),
                    CallPath::entry(),
                    &[argument],
                    &mut shared,
                )
                .unwrap()
                .unwrap()
        };
        call(argument(vec![0.5; 8], 1), &mut state);
        assert_eq!(state.executed_ops(), [OpIndex(0)]);
        let output = call(argument(vec![0.25; 8], 2), &mut state);
        assert_eq!(state.executed_ops(), [OpIndex(0)]);
        let Data::Value(Value::Float(FloatValue(volume))) = output.data.data else {
            panic!("a volume is a float");
        };
        assert!((volume - 0.25).abs() < 1e-6);
        call(argument(vec![0.25; 8], 2), &mut state);
        assert_eq!(state.executed_ops(), []);
    }
}
