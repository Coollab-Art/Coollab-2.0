//! A `Source` surfaces an already-existing ambient value or graph-owned
//! resource. Unlike an operation it produces no new information and is never
//! executed or cached - the runtime resolves it on reference. Sources live in
//! `Function::sources` (an unordered pool), indexed by `SourceIndex`.
//! See `85-IrGraph and OpList.md`.

use crate::operations::prelude::DataType;
use values::prelude::Value;
use variables::prelude::VariableId;

#[derive(Debug, Clone, Hash)]
pub enum Source {
    /// A fixed value baked into the graph.
    Constant(Value),
    /// Reads the current value of a blackboard variable.
    Variable(VariableId),
    /// The ambient per-frame render size (a parameter of `Runtime::render`).
    RenderSize,
    /// The ambient wall-clock date.
    Date,
    /// Supplied by the enclosing context (a Switcher scene / PerChannel loop,
    /// a call), read by `slot`; `data_type` is what the caller must pass.
    GraphInput { slot: usize, data_type: DataType },
}
