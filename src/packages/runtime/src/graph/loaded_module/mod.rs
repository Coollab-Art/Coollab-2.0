//! A `Module` loaded to run, and how a function of it is pulled: what
//! `LoadedModule::pull` runs, call after call. `loaded_function` plans each
//! function once; `call_pull` is one pull of one call; `state` is what a
//! simulation keeps between pulls. See `85-IrGraph and OpList.md`,
//! `218-Keys and Pull Execution.md`, `219-Cache Store.md` and `222-Flat
//! Module.md`.

mod call_pull;
mod loaded_function;
mod state;
#[cfg(test)]
mod tests;

pub use state::CallPath;
pub(crate) use state::{SimulationState, StateAccess};

use crate::gpu::frame_encoder::STAGING_CHUNK_SIZE;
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

/// What a call returned: its output, keyed, and what degrades it.
#[derive(Debug, Clone)]
pub(crate) struct CallOutput {
    pub data: KeyedData,
    pub warnings: Vec<Error>,
}

/// What an op running inside a call reaches of its simulation: the module
/// to call into, and the state kept under its call path - to change in a
/// step, to read in a render.
pub struct CallScope<'a> {
    pub(crate) module: &'a LoadedModule,
    pub(crate) state: StateAccess<'a>,
    pub(crate) path: CallPath,
    pub(crate) op: OpIndex,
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
                let executed = {
                    function.warm_up(self, &mut state, &mut shared)?;
                    std::mem::take(
                        state
                            .executed
                            .get_mut()
                            .unwrap_or_else(PoisonError::into_inner),
                    )
                };
                warmed.extend(executed.into_iter().map(|(_, op)| (id, op)));
            }
            Ok(())
        })();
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
        shared: &mut SharedContext<'_>,
    ) -> Result<Option<CallOutput>> {
        state.begin_step();
        let state = StateAccess::Step(state);
        self.pull(state, self.module.entry(), CallPath::entry(), &[], shared)
    }

    /// One render of the entry function: the pull of its output alone,
    /// which reads the simulation's state and changes none of it - at the
    /// size the last step pulled at, it finds the step's output, but on a
    /// frame whose step changed a switcher's state: the switcher was keyed
    /// by its state from before, and runs again.
    pub(crate) fn render_entry(
        &self,
        state: &SimulationState,
        shared: &mut SharedContext<'_>,
    ) -> Result<Option<CallOutput>> {
        let state = StateAccess::Render(state);
        self.pull(state, self.module.entry(), CallPath::entry(), &[], shared)
    }

    /// One pull of `function`, called at `path` with `arguments` - what its
    /// `GraphInput` sources read (the entry passes `&[]`; a `PerChannel` the
    /// channel buffer; a transition its two images and the progress).
    /// Computes every reachable op's key, then runs the ops whose output is
    /// not at hand, in index order.
    pub(crate) fn pull(
        &self,
        mut state: StateAccess<'_>,
        function: FunctionId,
        path: CallPath,
        arguments: &[KeyedData],
        shared: &mut SharedContext<'_>,
    ) -> Result<Option<CallOutput>> {
        let function = self.function(function)?;
        let op_count = function.function.operations.len();
        // A render works on a copy, so that it leaves the call as the step
        // left it.
        let memory = match &mut state {
            StateAccess::Step(state) => state.calls.remove(&path),
            StateAccess::Render(state) => state.calls.get(&path).cloned(),
        };
        let mut pull = CallPull {
            function,
            path,
            arguments,
            memory: memory.unwrap_or_else(|| CallMemory::new(op_count)),
            transients: HashMap::new(),
            keys: vec![None; op_count],
            asked_before: vec![false; op_count],
        };
        let result = pull.run(self, state.reborrow(), shared);
        let output = pull.output(shared);
        if let StateAccess::Step(state) = state {
            state.calls.insert(path, pull.memory);
        }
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
