use crate::prelude::*;

/// The contract every concrete `Op*` node implements. The runtime computes
/// every op's key centrally (`graph/key_pass.rs`) and calls `execute()` on
/// the ones whose cached outputs are not under that key. An op is a pure
/// function of its input pins, resolved via the context
/// (`ctx.resolve(&pin)`); the key pass lists the exceptions. An op keeps
/// nothing between executes: what lasts is state of the simulation, reached
/// through the context. GPU work is recorded into the pull's one encoder
/// (`ctx.frame`). New op kinds need a corresponding variant in
/// `crate::operations::OperationDesc`. See `85-IrGraph and OpList.md`,
/// `98-Pure Operations and Derived Versioning.md` and `222-Flat Module.md`.
pub trait Operation: Send + Sync + std::fmt::Debug {
    /// Human-readable label for debugging and GPU resource labeling.
    fn label(&self) -> &str;

    /// Run this op, resolving its input pins via `ctx`. Returns one `Data`
    /// per output pin, in `output_pin_specs()` order; what degrades them
    /// without failing goes to `ctx.warn`. See `125-Multi-Output Operations.md`.
    fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>>;
}
