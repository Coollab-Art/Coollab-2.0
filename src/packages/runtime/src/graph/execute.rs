use crate::jobs::Job;
use crate::prelude::*;

/// The contract every concrete `Op*` node implements. The runtime computes
/// every op's key centrally (`graph/key_pass.rs`) and calls `execute()` on
/// the ones whose cached outputs are not under that key. An op is a pure
/// function of its input pins, resolved via the context
/// (`ctx.resolve(&pin)`); the key pass lists the exceptions. An op keeps
/// nothing between executes: what lasts is state of the simulation, reached
/// through the context. GPU work is recorded into the pull's one encoder
/// (`ctx.shared.frame`). New op kinds need a corresponding variant in
/// `crate::operations::Operation`. See `85-IrGraph and OpList.md`,
/// `98-Pure Operations and Derived Versioning.md` and `222-Flat Module.md`.
pub trait Execute {
    /// Human-readable label for debugging and GPU resource labeling.
    fn label(&self) -> &str;

    /// Run this op, resolving its input pins via `ctx`: its outputs, one
    /// `Data` per output in the order the compiler's node declares them, or
    /// the job that computes them when that is slow work - a file read, a
    /// decode. What degrades them without failing goes to `ctx.warn`. See
    /// `125-Multi-Output Operations.md` and `228-Async Ops as Jobs.md`.
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput>;
}

/// What running an op gives.
#[derive(Debug)]
pub enum OpOutput {
    Ready(Vec<Data>),
    /// Slow work the runtime hands to its spawner, whose result is the op's
    /// outputs. Only an op `Operation::is_job` declares returns one.
    Job(Job),
    /// A function it called has no output yet: a job it waits on is not
    /// done ([`CallOutcome::Pending`]).
    Pending,
}
