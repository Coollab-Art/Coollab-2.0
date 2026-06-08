use crate::prelude::*;
use variables::prelude::VariableStore;

/// Where a node executes. Drives command-encoder batching: consecutive `Gpu`
/// nodes share one `wgpu::CommandEncoder`, flushed only when a `Cpu` node
/// reads a GPU node's output or at end-of-frame. See "Command encoder
/// batching" in CLAUDE.md.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Cpu,
    Gpu,
}

/// Describes whether a node's output has changed.
#[allow(dead_code)] // TODO(Runtime) some variants are not currently produced by any node - see TODOs below
pub enum NodeVersion {
    /// The node's output never changes after the first execution (e.g. transparent pixel, constant value).
    NeverChanges,
    /// The node's output depends on these inputs. The u64 is a hash of all input versions.
    /// If the hash matches the cached one, the node can be skipped.
    DependsOn(u64),
    /// The node always produces a new output (e.g. random values, webcam).
    AlwaysChanges, // TODO(Runtime) This will probably never be used, i think most (all?) nodes should pause when the time pauses
}

/// Per-frame contract every concrete `Rtn*` node implements. The runtime walks
/// the graph in topological order calling `version()` (cache check), then
/// `execute()` if needed. `kind()` controls encoder batching; `preload()` runs
/// once at graph creation; `on_before_frame()` runs each frame before
/// `execute()`. New node kinds need a corresponding
/// variant in `runtime_desc::RuntimeNodeDesc`. Inputs arrive in the order
/// declared by `RuntimeNodeDesc::input_nodes`; see `84-Pure Node Inputs.md`.
pub trait RuntimeNode: Send + Sync + std::fmt::Debug {
    /// Human-readable label for debugging and GPU resource labeling.
    fn label(&self) -> &str;

    /// Run one frame of this node. `inputs[i]` is the value supplied by the
    /// i-th of this node's declared `input_nodes`, gathered by the runtime
    /// before this call. The slice's order matches the desc's `nodes_we_depend_on()`.
    fn execute(
        &mut self,
        inputs: &[&VersionedRuntimeData],
        ctx: &mut ExecutionContext,
    ) -> Result<RuntimeData>;

    /// Whether this node runs on the CPU or GPU.
    /// Used by `Runtime::update()` in `runtime.rs` for command encoder batching:
    /// consecutive GPU nodes share a single encoder, which gets flushed when a CPU
    /// node depends on GPU results or at the end of the frame.
    fn kind(&self) -> NodeKind;

    /// Hash of all inputs that affect this node's output. `inputs[i].version`
    /// is the version of the i-th declared `input_nodes` source. Implementors
    /// also factor in variable versions, render_size, etc.
    fn version(
        &self,
        inputs: &[&VersionedRuntimeData],
        ctx: &VersionContext,
    ) -> Result<NodeVersion>;

    /// Preload resources (images, etc.) so they're ready before first execute.
    /// Called on all nodes (including inactive switcher subgraphs) at graph creation time.
    /// See `60-Lock Contention and Image Preloading.md`.
    fn preload(&mut self, _image_library: &mut ImageLibrary) {}

    /// Called once per frame before execute(), with mutable variable access.
    fn on_before_frame(&mut self, _variables: &mut dyn VariableStore) {}
}
