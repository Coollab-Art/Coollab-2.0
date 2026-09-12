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
//! - `gpu_helpers` / `image` - composites standing for a piece of GPU rendering
//!   plumbing (`DtnFullscreenPass`, `DtnMeshPass`, `DtnInitialColorAttachment`,
//!   ...) or for an image-domain operation (`DtnLoadImage`,
//!   `DtnSquareRenderSize`). They expand away.
//! - `isf` / `shadertoy` / `renderer_3d` - composites standing for a whole
//!   renderer or an imported shader format. They expand away too; most of those
//!   modules is parsing and shader authoring.
//!
//! `shader_interface` is what connects the two halves: it reflects a
//! `naga::Module`'s declared interface and turns it into the IR nodes a pass
//! needs, so the pass helpers never hard-code a binding.
//!
//! See `85-IrGraph and OpList.md`, `92-IR Layer in Compiler.md`,
//! `135-Dtn Nodes and Compiler Phases.md`, and `145-Compiler Crate Merge.md`
//! (why one crate, and why the module tree is shaped this way).

// So the absolute `::compiler::ir::*` paths the `DataNode` derive emits
// resolve here too, not only in the crates that depend on us.
extern crate self as compiler;

mod color_spaces;
mod compile;
mod convert;
mod convgraph;
mod effect_role;
mod glsl;
mod parsing;
mod plug_inputs;

pub mod data_graph;
pub mod gpu_helpers;
pub mod image;
pub mod ir;
pub mod isf;
pub mod pin;
pub mod renderer_3d;
pub mod shader_interface;
pub mod shadertoy;
pub mod text;

pub use compile::{compile, expand, verify_signature};
pub use effect_role::*;
pub use plug_inputs::*;
