use crate::graph::RtFunction;
use crate::prelude::*;
use variables::prelude::VariableStore;

/// Where a node executes. Drives command-encoder batching: consecutive `Gpu`
/// nodes share one `wgpu::CommandEncoder`, flushed only when a `Cpu` node
/// reads a GPU node's output or at end-of-frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpKind {
    Cpu,
    Gpu,
}

/// Per-frame contract every concrete `Op*` node implements. The runtime
/// computes every op's key centrally (`graph/key_pass.rs`) and calls
/// `execute()` on the ones whose cached outputs are not under that key. An
/// op is a pure function of its input pins, resolved via the context
/// (`ctx.resolve(&pin)`); the key pass lists the exceptions. `kind()`
/// controls encoder batching; `on_before_frame()` runs each frame before
/// `execute()`. New op kinds need a corresponding variant in
/// `crate::operations::OperationDesc`. See `85-IrGraph and OpList.md` and
/// `98-Pure Operations and Derived Versioning.md`.
pub trait Operation: Send + Sync + std::fmt::Debug {
    /// Human-readable label for debugging and GPU resource labeling.
    fn label(&self) -> &str;

    /// Run one frame of this op, resolving its input pins via `ctx`. Returns one
    /// `Data` per output pin, in `output_pin_specs()` order.
    /// See `125-Multi-Output Operations.md`.
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>>;

    /// Whether this op runs on the CPU or GPU, which drives command-encoder
    /// batching (see [`OpKind`]).
    fn kind(&self) -> OpKind;

    /// Called once per frame before execute(), with mutable variable access.
    /// The ops of [`Self::live_functions`] get it too, from the runtime.
    fn on_before_frame(&mut self, _variables: &mut dyn VariableStore) {}

    /// What degrades this op's output right now without failing it - a video
    /// with no frame rate, played at 30 fps. The current state, not a
    /// history: a warning goes away with its cause. The ops of
    /// [`Self::live_functions`] are asked too, by the runtime.
    fn collect_warnings(&self, _warnings: &mut Vec<Error>) {}

    /// The functions this op runs inside it that are live this frame - a
    /// switcher's scenes on screen. The runtime walks them for every per-op
    /// hook, so an op holding a function only says which are live.
    fn live_functions(&self) -> Vec<&RtFunction> {
        Vec::new()
    }

    /// [`Self::live_functions`], the same ones, mutably.
    fn live_functions_mut(&mut self) -> Vec<&mut RtFunction> {
        Vec::new()
    }
}
