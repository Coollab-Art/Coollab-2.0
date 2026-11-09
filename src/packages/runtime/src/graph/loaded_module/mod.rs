mod call_pull;
mod carry_over;
mod loaded_function;
mod state;
#[cfg(test)]
mod tests;

pub use state::CallPath;
pub(crate) use state::{PullKind, SimulationState, StateAccess};

use crate::gpu::frame_encoder::STAGING_CHUNK_SIZE;
use crate::jobs::{EvaluationMode, InlineSpawn, JobTable, PullJobs};
use crate::operations::{FunctionId, Module};
use crate::prelude::*;
use call_pull::CallPull;
use loaded_function::LoadedFunction;
use state::CallMemory;
use std::path::Path;
use std::sync::PoisonError;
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
/// How a pull runs is on `CallPull`.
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

/// What a `Pulled::Ready` carries: the output, keyed, and what degrades it.
#[derive(Debug, Clone)]
pub(crate) struct PulledOutput {
    pub data: KeyedData,
    pub warnings: Vec<Error>,
}

/// What a pull gave.
#[derive(Debug)]
pub(crate) enum Pulled {
    /// Its output, `None` for a function with none.
    Ready(Option<PulledOutput>),
    /// Its output waits on a job, and nothing stands in for it.
    Pending,
}

/// What a call's output would be keyed by, from its keys alone: what an op
/// calling it predicts its own key by, before it runs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PredictedOutput {
    /// `None` while it is pending.
    pub key: Option<Key>,
    /// Computed, in part, from what stands in for a pending op.
    pub loading: bool,
    /// Its key changes every pull (`CallPull::volatile`).
    pub volatile: bool,
    /// The call starts a job: its caller makes it, even with its own output
    /// at hand.
    pub starts_jobs: bool,
}

impl PredictedOutput {
    pub(crate) const PENDING: Self = Self {
        key: None,
        loading: false,
        volatile: false,
        starts_jobs: false,
    };
}

/// Whether a step begins, or finishes one that was pending: the same step,
/// whose clocks already moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepStart {
    Begin,
    Resume,
}

/// What an op running inside a call reaches of its simulation: the module
/// to call into, and the state kept under its call path - to change in a
/// step, to read in a render.
pub struct CallScope<'a> {
    pub(crate) module: &'a LoadedModule,
    /// The function the call runs: what declares its states.
    pub(crate) function: &'a Function,
    pub(crate) state: StateAccess<'a>,
    pub(crate) path: CallPath,
    pub(crate) op: OpIndex,
}

impl LoadedModule {
    /// `module`, loaded for the simulation of `state`, which the warm-up
    /// keys its ops for: a file read with no content hash is keyed by its
    /// simulation, which then finds it done.
    pub(crate) fn load(
        context: &InstantiationContext,
        module: Arc<Module>,
        state: &mut SimulationState,
    ) -> Result<Self> {
        let mut functions = HashMap::new();
        for (id, _) in module.functions() {
            load_function(&module, id, &mut functions)?;
        }
        let mut loaded = Self {
            module,
            functions,
            warmed: Vec::new(),
        };
        loaded.warmed = loaded.warm_up(context, state)?;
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
            .with_internal_context(|| format!("the module has no function {id:?}"))
    }

    /// Runs, in one frame, every function's ops of constant inputs
    /// (`is_warmable`) whose output is kept, published or a root, and not
    /// already in the store, with the operands they need, and the entry's
    /// calls of constant arguments to functions that read nothing a frame
    /// provides: their memory is the simulation's, under the path a frame
    /// calls them at. The first render
    /// finds them done, and the slow ones (a shader compile, 100 ms+ for a
    /// big graph and seconds through DX12's compiler, a file read, an image
    /// decode) happen where the module is loaded. What another simulation
    /// already published is not run again. See the vault's
    /// `Graph Warm-Up.md`, `217-Instantiation Off the UI Thread.md` and
    /// `219-Cache Store.md`.
    fn warm_up(
        &self,
        context: &InstantiationContext,
        state: &mut SimulationState,
    ) -> Result<Vec<(FunctionId, OpIndex)>> {
        // These ops read nothing a frame provides: no variables, no render
        // size, no state.
        let no_variables = Blackboard::default();
        // Its slow ops' jobs run on the instantiating thread.
        let table = JobTable::default();
        let jobs = PullJobs::new(&table, &InlineSpawn, EvaluationMode::Await);
        let gpu = context.gpu;
        let mut frame = FrameEncoder::new(
            gpu.clone(),
            StagingBelt::new(gpu.device.clone(), STAGING_CHUNK_SIZE),
            context.store.clone(),
        );
        let mut shared = SharedContext {
            gpu,
            variables: &no_variables,
            render_size: None,
            frame: &mut frame,
            store: context.store,
            audio_capture: None,
            files_root: context.files_root,
            jobs: &jobs,
        };
        let mut warmed = Vec::new();
        let result = (|| -> Result<()> {
            for (&id, function) in &self.functions {
                let executed = {
                    let memory = CallMemory::new(function.function.operations.len());
                    // Warmed at the entry's path: only the entry's calls are
                    // made where a frame makes them.
                    let makes_calls = id == self.module.entry();
                    CallPull::new(function, CallPath::entry(), &[], &[], memory).warm_up(
                        self,
                        makes_calls,
                        state,
                        &mut shared,
                    )?;
                    std::mem::take(
                        state
                            .executed
                            .get_mut()
                            .unwrap_or_else(PoisonError::into_inner),
                    )
                };
                // The function's own: what its calls ran is under their paths.
                warmed.extend(
                    executed
                        .into_iter()
                        .filter(|(path, _)| *path == CallPath::entry())
                        .map(|(_, op)| (id, op)),
                );
            }
            Ok(())
        })();
        // Flushed even when a warm-up fails: what it recorded is submitted.
        let flushed = frame.flush();
        result?;
        flushed?;
        Ok(warmed)
    }

    /// One step of the entry function: the pull of its output and its
    /// sinks, which moves the simulation's state (`223-Step and Render.md`).
    pub(crate) fn step_entry(
        &self,
        state: &mut SimulationState,
        start: StepStart,
        shared: &mut SharedContext<'_>,
    ) -> Result<Pulled> {
        match start {
            StepStart::Begin => state.begin_step(),
            StepStart::Resume => {}
        }
        let state = StateAccess::Step(state);
        self.pull(state, self.module.entry(), CallPath::entry(), &[], shared)
    }

    /// One render of the entry function: reads the simulation's state,
    /// changes nothing a later frame shows. At the size the last step pulled
    /// at, it finds the step's output - except after a step that changed a
    /// switcher's state, which the switcher was keyed before: it runs again.
    pub(crate) fn render_entry(
        &self,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> Result<Pulled> {
        let state = StateAccess::Render(state);
        self.pull(state, self.module.entry(), CallPath::entry(), &[], shared)
    }

    /// One pull of `function`, called at `path` with `arguments`, what its
    /// `GraphInput` sources read. Computes every reachable op's key, then
    /// runs the ops whose output is not at hand, in index order.
    pub(crate) fn pull(
        &self,
        mut state: StateAccess<'_>,
        function: FunctionId,
        path: CallPath,
        arguments: &[KeyedData],
        shared: &mut SharedContext<'_>,
    ) -> Result<Pulled> {
        let function = self.function(function)?;
        // A render works on a copy, so that it leaves the call as the step
        // left it.
        let memory = match &mut state {
            StateAccess::Step(state) => state.calls.remove(&path),
            StateAccess::Render(state) => state.calls.get(&path).cloned(),
        }
        .unwrap_or_else(|| CallMemory::new(function.function.operations.len()));
        let argument_keys: Vec<Key> = arguments.iter().map(|argument| argument.key).collect();
        let argument_data: Vec<Data> = arguments
            .iter()
            .map(|argument| argument.data.clone())
            .collect();
        let mut pull = CallPull::new(
            function,
            path.clone(),
            &argument_keys,
            &argument_data,
            memory,
        );
        let output = pull
            .run(self, state.reborrow(), shared)
            .and_then(|()| pull.output(shared));
        // Kept even when the pull failed: what ran is still what the call
        // last made.
        if let StateAccess::Step(state) = state {
            let mut memory = pull.into_memory();
            memory.pulled_in_step = state.step_count;
            state.calls.insert(path, memory);
        }
        output
    }

    /// What a pull of `function`, called at `path` with arguments of
    /// `argument_keys`, would key its output by: its keys computed, nothing
    /// run or changed.
    pub(crate) fn predict_call(
        &self,
        state: &SimulationState,
        function: FunctionId,
        path: CallPath,
        argument_keys: &[Key],
        pull: PullKind,
        shared: &SharedContext<'_>,
    ) -> Result<PredictedOutput> {
        let function = self.function(function)?;
        let memory = state
            .calls
            .get(&path)
            .cloned()
            .unwrap_or_else(|| CallMemory::new(function.function.operations.len()));
        CallPull::new(function, path, argument_keys, &[], memory)
            .predict_output(self, state, pull, shared)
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
    for callee in function.callees()? {
        load_function(module, callee, loaded)?;
    }
    let function = LoadedFunction::new(function, |callee| {
        loaded
            .get(&callee)
            .internal_context("a callee was loaded after its caller")
    })?;
    loaded.insert(id, function);
    Ok(())
}
