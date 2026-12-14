//! The app-agnostic compiler: it turns a graph of HirNodes into the `Executable`
//! the `runtime` crate runs. A pure backend: it
//! takes a `HirGraph` and knows no scene format - the ISF importer is
//! the `isf` crate, built on the HirNode
//! vocabulary this crate exports. Nothing in this crate knows about Coollab;
//! the app-specific side (the scene library, the graph the user authors) is
//! `coollab-scenes` and `coollab-formats`.
//!
//! The phases have exact names:
//!
//! ```text
//!                       compiler                        |            runtime
//! HirGraph --expand--> IrGraph --codegen--> Executable --instantiate--> Simulation
//! ```
//!
//! **expand** turns a HirNode into IrNodes in an `IrGraph` (a composite becomes
//! atomics) - that is what `graph.add_node(node)` does, for every HirNode;
//! **codegen** turns one built graph into a `DataFunction` of the `Executable`;
//! **`compile_unit`** is the composition, run once per unit, and the only way
//! to an executable (codegen is not exported): it runs the passes between the two
//! (`insert_bakes`, placing every bake - of a ValueFunction where data is read, or where a
//! composition decided to read it baked - then
//! `insert_conversions`, converting what reaches an input in another encoding or
//! ValueType than it declares, a subtype's included, and following along the
//! wires the encoding each producer declares). It compiles the
//! root - through `compile_root`, which first fits its ImageData to the render
//! size - and each
//! [`Callee`] the root reaches - a gated container's body, a scene a
//! `HirCall` places - each built, then compiled on its own, in a task of its
//! own, and linked in as a function the caller calls. Expansion is
//! synchronous, so any HirNode can be added anywhere; the asynchrony is
//! codegen's, which starts every callee before awaiting any. **Compilation
//! ends at the executable** - instantiation is the runtime's side, not a compiler
//! phase.
//!
//! HirNodes come in three families, all written with the vocabulary of `hir_graph` (the `HirNode`
//! trait family, `HirGraph`) and `pin`; only the atomics survive expansion:
//! - `ir::ir_nodes` - the atomics, one per `IrNode` variant, mirroring
//!   `runtime`'s `operations`. These *are* the IR; `ir` owns the `IrGraph` and its codegen.
//! - the per-domain composites:
//!   - `gpu_helpers`, a piece of GPU rendering plumbing: `HirFullscreenPass`, `HirMeshPass`,
//!     `HirAllInOneComputePass`, `HirInitialColorAttachment`, `HirBake` of a `HirValueFunction`
//!     into its ImageData (`bakes.rs`), ...
//!   - `image`, an image-domain operation: `HirLoadImage`, `HirSquareRenderSize`,
//!     `HirImagePixels`.
//!   - `table`, composites over a Table's columns (`HirLoadCsv`, `HirForEachColumn`,
//!     `HirAudioWindow`, `HirDownmix`, and the table operations `HirKeepFirstRows`,
//!     `HirSortRows`, `HirFilterRows`, `HirAddColumns`),
//!     unrolled per column as they expand, each built against the Table it is given, whatever its
//!     columns, and `HirCallOnEachRow`, a scene fed to an input calling it on each row. An
//!     operation choosing rows chooses them once, as indices, then gathers each column at them
//!     (`HirGatherElements`).
//!   - `particles`, a particle system and what draws it (`HirParticleSystem`,
//!     `HirParticleSprites`).
//! - `renderer_3d` / `text` - composites standing for a whole renderer (`HirRenderText`,
//!   `HirText`).
//!
//! A scene - an ISF, an image file - is not a composite: its format builds
//! its graph, a `HirGraph`, which compiles to an `Executable` of its own, once -
//! once per [`BoundSlots`]: the types its generic inputs are bound to, the
//! scenes fed to its inputs calling one on each row - and a `HirCall`
//! placing it links that executable in, each call keeping its own state; a
//! `HirForEachRow` calls it once per row of a Table (a Filter's predicate), each row keeping its
//! own. A HirNode generating code it must compile (`HirSideBySide`'s ISF) is
//! a call too, of a [`Callee`] of its own, so that build runs in a task rather
//! than within `expand`.
//!
//! **Functions crossing calls**: a ValueFunction never reaches codegen, so a function wired into
//! a call, or returned by one, crosses it as its code (`FunctionCode`, composed where it is
//! wired, identified by what it composes into) and the data that code reads, its captures. The
//! callee is compiled once per code wired into it, a specialization its caller expands from the
//! callee's built graph - each function parameter a `HirCapturedFunction` reading the captures
//! passed as arguments - and the code of each function it returns is composed by its caller, its
//! captures returned as outputs. So every callee is made when the HirNode calling it is
//! (`HirNode::callees`), and `compile_unit` builds them all, in parallel, before one expansion
//! (`build_callees`). A callee lives while a graph placing it or an executable linking it does:
//! its holder keeps it by weak reference ([`WeakCallees`]).
//!
//! **The values a graph reads from outside its code** - an unwired input's, keyed by its authored
//! scene, its UiNode and its slot (`runtime::ValueKey`) - ride on the reads of them
//! (`HirGraph::stored_read`, one per key) and land on each unit's function, so compilation stays
//! inert: a simulation seeds its value store from `executable.stored_reads()` when it is
//! instantiated.
//!
//! `shader_interface` is what connects the two halves: it reflects a
//! `naga::Module`'s declared interface and turns it into the IrNodes a pass
//! needs. [`WgslComposer`] builds the WGSL such a pass takes out of parts written apart, whose
//! names would collide.
//!
//! See `85-IrGraph and OpList.md`, `92-IR Layer in Compiler.md`,
//! `135-Dtn Nodes and Compiler Phases.md`, and `145-Compiler Crate Merge.md`
//! (why one crate, and why the module tree is shaped this way).

// So the absolute `::compiler::` paths the `HirNode` derive emits
// resolve here too, not only in the crates that depend on us.
extern crate self as compiler;

mod bakes;
mod bound_slots;
mod builtin_modules;
mod callee;
mod compile;
mod convert;
pub mod debug_options;
mod encodings;
mod frame;
mod glsl_uniform_block;
mod load_file;
mod parse_wgsl;
mod plug_inputs;
mod roles;
#[cfg(test)]
mod test_utils;
mod uniform_field;
mod wgsl_composer;
mod worth_baking;

pub mod gpu_helpers;
pub mod hir_graph;
pub mod image;
pub mod ir;
pub mod particles;
pub mod pin;
pub mod renderer_3d;
pub mod shader_interface;
pub mod table;
pub mod text;

pub use bound_slots::{BoundFunction, BoundSlots, OutputsAs};
pub use callee::{BuildFuture, Built, Callee, Compiled, WeakCallees};
pub use compile::{NotShownAsAnImage, compile_root, compile_unit, rendered_output_type};
pub use convert::{convert, convert_function_with, convert_implicitly, convert_with};
pub use debug_options::CompileDebugOptions;
pub use frame::FRAME_WGSL;
pub use glsl_uniform_block::{
    BuiltinUniform, GlslUniformBlock, GlslUniformField, builtin_roles_read, glsl_type_of_encoding,
};
pub use plug_inputs::*;
pub use roles::{RoleProducers, connect_role_inputs, role_input};
pub use uniform_field::wgsl_type_of;
#[cfg(any(test, feature = "test-support"))]
pub use wgsl_composer::StaticModules;
pub use wgsl_composer::{
    CodeEnvironment, GenericBindings, ModulePath, ModuleResolver, PartNames, ResolvedModule,
    SharedModuleResolver, WgslComposer, WrittenNames, family_aliases_wgsl, imported_modules,
    is_wgsl_word, module_file_dimension, module_file_read_by,
};
pub use worth_baking::{
    BakeDecision, BakeDecisions, BakeLoss, BakeOverride, BakeSetting, RecordedBake,
};
