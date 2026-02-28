use crate::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Cpu,
    Gpu,
}

/// Describes whether a node's output has changed.
pub enum NodeVersion {
    /// The node's output never changes after the first execution (e.g. transparent pixel, constant value).
    NeverChanges,
    /// The node's output depends on these inputs. The u64 is a hash of all input versions.
    /// If the hash matches the cached one, the node can be skipped.
    DependsOn(u64),
    /// The node always produces a new output (e.g. random values, webcam).
    AlwaysChanges, // TODO This will probably never be used, i think most (all?) nodes should pause when the time pauses
}

pub trait RuntimeNode: Send + Sync + std::fmt::Debug {
    /// The `ctx` is `&mut` because GPU nodes need to write to the shared command encoder.
    fn execute(&self, ctx: &mut ExecutionContext) -> RuntimeData;

    /// Whether this node runs on the CPU or GPU.
    /// Used by `Runtime::update()` in `runtime.rs` for command encoder batching:
    /// consecutive GPU nodes share a single encoder, which gets flushed when a CPU
    /// node depends on GPU results or at the end of the frame.
    fn kind(&self) -> NodeKind;

    /// Hash of all inputs that affect this node's output.
    /// Includes dependency output versions, variable versions, render_size, etc.
    /// Each node is responsible for checking ALL its inputs, including node dependencies.
    fn version(&self, ctx: &VersionContext) -> NodeVersion;
}
