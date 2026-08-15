//! The node-authoring vocabulary, shared by every node - the IR atomics and the
//! composites that expand away alike. `DataNode` is the pin surface every node
//! has; `TypedDataNode` is the one `expand_into` each node writes; the rest
//! (`ErasedDataNode`, `ErasedOutputs`, `AddressedOutputs`) are the erasure
//! machinery that lets a container hold any node and still hand back the right
//! output shape. `DataGraph` is the nestable, editable graph these build.
//!
//! Deliberately not under `ir`: an `IrGraph` is one *result* of expanding these,
//! and a composite implements all of this while having no IR form at all. See
//! `145-Compiler Crate Merge.md`.

mod graph;
mod node;

pub use graph::DataGraph;
pub use node::*;
