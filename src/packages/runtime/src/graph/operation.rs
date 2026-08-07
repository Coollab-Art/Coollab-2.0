use crate::prelude::*;
use variables::prelude::VariableStore;

/// Where a node executes. Drives command-encoder batching: consecutive `Gpu`
/// nodes share one `wgpu::CommandEncoder`, flushed only when a `Cpu` node
/// reads a GPU node's output or at end-of-frame. See "Command encoder
/// batching" in CLAUDE.md.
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
/// pins via the context (`ctx.resolve_*` / `ctx.hash_input`). `kind()` controls
/// encoder batching; `preload()` runs once at graph creation; `on_before_frame()`
/// runs each frame before `execute()`. New op kinds need a corresponding variant
/// in `crate::operations::OperationDesc`. See `85-IrGraph and OpList.md`.
pub trait Operation: Send + Sync + std::fmt::Debug {
    /// Human-readable label for debugging and GPU resource labeling.
    fn label(&self) -> &str;

    /// Run one frame of this op, resolving its input pins via `ctx`. Returns one
    /// `Data` per output pin, in `output_pin_specs()` order.
    /// See `125-Multi-Output Operations.md`.
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>>;

    /// Whether this op runs on the CPU or GPU.
    /// Used by `Runtime::update()` in `runtime.rs` for command encoder batching:
    /// consecutive GPU ops share a single encoder, which gets flushed when a CPU
    /// op depends on GPU results or at the end of the frame.
    fn kind(&self) -> OpKind;

    /// Hash of everything affecting this op's output: each input pin (via
    /// `ctx.hash_input`) plus variable versions, render size, etc.
    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion>;

    /// Preload resources (images, etc.) so they're ready before first execute.
    /// Called on all nodes (including inactive switcher subgraphs) at graph creation time.
    /// See `60-Lock Contention and Image Preloading.md`.
    fn preload(&mut self, _ctx: &mut PreloadContext) {}

    /// Called once per frame before execute(), with mutable variable access.
    fn on_before_frame(&mut self, _variables: &mut dyn VariableStore) {}
}
