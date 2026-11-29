//! The HirNode-authoring vocabulary, shared by every HirNode - the IR atomics
//! and the composites that expand away alike. `HirNode` is the pin surface
//! every HirNode has; `TypedHirNode` is the one `expand_into` each HirNode
//! writes; the rest (`ErasedHirNode`, `ErasedOutputs`, `AddressedOutputs`) are
//! the erasure machinery that lets a container hold any HirNode and still hand
//! back the right output shape. `HirGraph` is the nestable, editable graph these build.
//!
//! Deliberately not under `ir`: an `IrGraph` is one *result* of expanding these,
//! and a composite implements all of this while having no IR form at all. See
//! `145-Compiler Crate Merge.md`.

mod graph;
mod node;

pub use graph::HirGraph;
pub use node::*;
