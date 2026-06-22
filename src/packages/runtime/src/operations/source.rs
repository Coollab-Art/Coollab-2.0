//! A `Source` surfaces an already-existing ambient value or graph-owned
//! resource. Unlike an operation it produces no new information and is never
//! executed or cached - the runtime resolves it on reference. Sources live in
//! `OpSequenceDesc::sources` (an unordered pool), indexed by `SourceIndex`.
//! See `85-IrGraph and OpList.md`.

use crate::operations::resource_id::ResourceIndex;
use values::prelude::Value;
use variables::prelude::VariableId;

#[derive(Debug, Clone)]
pub enum Source {
    /// A fixed value baked into the graph.
    Constant(Value),
    /// Reads the current value of a blackboard variable.
    Variable(VariableId),
    /// A scalar field of a `Time` blackboard variable, as a `Float` value.
    TimeField { id: VariableId, field: TimeField },
    /// The ambient per-frame render size (a parameter of `Runtime::render`).
    RenderSize,
    /// The ambient wall-clock date.
    Date,
    /// Reads the read-side of a ping-pong texture resource.
    PingPongRead { resource_index: ResourceIndex },
    /// Supplied by the enclosing context (a Switcher scene / PerChannel loop),
    /// read by `slot`.
    GraphInput { slot: usize },
}

/// Which scalar to extract from a `Time` variable. See `65-Time and FrameIndex Variable Types.md`.
#[derive(Debug, Clone, Copy)]
pub enum TimeField {
    Time,
    DeltaTime,
    FrameRate,
}
