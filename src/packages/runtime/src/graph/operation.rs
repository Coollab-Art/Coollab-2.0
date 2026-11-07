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

/// Describes whether a node's output has changed.
pub enum OpVersion {
    /// The node's output never changes after the first execution (e.g. transparent pixel, constant value).
    NeverChanges,
    /// The node's output depends on these inputs. The u64 is a hash of all input versions.
    /// If the hash matches the cached one, the node can be skipped.
    DependsOn(u64),
    /// The node always produces a new output (e.g. random values, webcam).
    AlwaysChanges, // TODO(Runtime) This will probably never be used, i think most (all?) nodes should pause when the time pauses
}

/// Per-frame contract every concrete `Op*` node implements. The runtime walks
/// the operation sequence in topological order calling `version()` (cache
/// check), then `execute()` if needed. Each op resolves its own typed input
/// pins via the context (`ctx.resolve(&pin)` / `ctx.hash_input`). `kind()` controls
/// encoder batching; `on_before_frame()` runs each frame before `execute()`.
/// New op kinds need a corresponding variant in
/// `crate::operations::OperationDesc`. See `85-IrGraph and OpList.md`.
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

    /// Hash of everything affecting this op's output - forget a dependency and
    /// its output goes stale. Ambient values (render size, variables, time)
    /// reach an op through its input pins, so a pure op is just
    /// `ctx.version_from_inputs(..)`, and one with no input pins is
    /// `NeverChanges`. Only an op reading genuinely external state hashes it on
    /// top of `ctx.hash_inputs`, or returns `AlwaysChanges`.
    /// See `98-Pure Operations and Derived Versioning.md`.
    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion>;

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
