use crate::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Cpu,
    Gpu,
}

pub trait RuntimeNode: Send + Sync + std::fmt::Debug {
    /// The `ctx` is `&mut` because GPU nodes need to write to the shared command encoder.
    fn execute(&self, ctx: &mut ExecutionContext) -> RuntimeData;

    /// Whether this node runs on the CPU or GPU.
    /// Used by `Runtime::update()` in `runtime.rs` for command encoder batching:
    /// consecutive GPU nodes share a single encoder, which gets flushed when a CPU
    /// node depends on GPU results or at the end of the frame.
    fn kind(&self) -> NodeKind;
}
