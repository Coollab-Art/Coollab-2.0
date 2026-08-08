//! The app-agnostic compiler: it turns a graph of nodes into the flat,
//! executable `RtFunctionDesc` the `runtime` crate runs. Both halves live here -
//! the source-language frontends (`isf`, `shadertoy`, `glsl`) and the IR backend
//! (`ir`, `ir::codegen`). Nothing in this crate knows about Coollab; the
//! app-specific side (the node library, layers, switchers) is
//! `compiler-frontend`.
//!
//! The phases have exact names:
//!
//! ```text
//!                     compiler                      |            runtime
//! DataGraph --expand--> IrGraph --codegen--> RtFunctionDesc --instantiate--> RtFunction
//! ```
//!
//! **expand** turns a node into nodes in an `IrGraph` (a composite becomes
//! atomics) - that is what `graph.add_node(node)` does, for every node;
//! **codegen** turns one built graph into the executable desc; **`compile`** is
//! the composition, run once per compilation unit (the root, plus each *gated*
//! container, which `codegen` re-enters `compile` for). **Compilation ends at
//! the desc** - instantiation is the runtime's side of the `Desc` boundary, not
//! a compiler phase.
//!
//! Nodes come in three families:
//! - `ir::ir_nodes` - the atomics, one per `IrNode` variant, mirroring
//!   `runtime`'s `operations`. These *are* the IR.
//! - `gpu_helpers` - composites standing for a piece of GPU rendering plumbing
//!   (`DtnFullscreenPass`, `DtnInitialColorAttachment`, ...). They expand away.
//! - `isf` / `shadertoy` - composites importing a whole shader in a foreign
//!   format. They expand away too; most of those modules is parsing.
//!
//! See `85-IrGraph and OpList.md`, `92-IR Layer in Compiler.md`,
//! `135-Dtn Nodes and Compiler Phases.md`, and `141-Compiler Crate Merge.md`
//! (why one crate, and why the module tree is shaped this way).

// So the absolute `::compiler::ir::*` paths the `DataNode` derive emits
// resolve here too, not only in the crates that depend on us.
extern crate self as compiler;

mod color_spaces;
mod compile;
mod convgraph;
mod glsl;
mod parsing;
mod plug_inputs;
mod shader_reflection;
mod uniforms;

pub mod data_graph;
pub mod gpu_helpers;
pub mod ir;
pub mod isf;
pub mod pin;
pub mod shadertoy;

pub use compile::{compile, verify_signature};
pub use plug_inputs::*;
pub use shader_reflection::{reflect_bind_group_layouts, reflect_ubo_layout};
