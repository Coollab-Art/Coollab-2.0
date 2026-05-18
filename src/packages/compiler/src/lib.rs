//! Compiles user-authored node graphs (ISF shaders, switchers) into a
//! `runtime_desc::RuntimeGraphDesc` that the `runtime` crate can execute.
//! Each ISF (and, in the future, each Scene) compiles to a self-contained
//! `CompiledModule` (`compiled_module.rs`); the linker (`link.rs`) combines
//! modules into a parent graph by wrapping each one as a `Subgraph` node
//! and wiring per-pin connections. The final step `finalize_for_runtime`
//! resolves any remaining unwired pins to the magenta debug signal.
//!
//! Entry points: `compile_isf` (single ISF -> `CompiledModule`),
//! `link::link_chain` (compose modules), `link::finalize_for_runtime`
//! (handoff to runtime), `compile_switcher` (multi-scene + post-layers).

mod color_spaces;
pub mod compile_isf; // TODO(Compiler) should not be public
pub mod compile_switcher;
pub mod compiled_module;
mod convgraph;
mod error;
mod glsl_to_naga_module;
pub mod isf;
pub mod link;
pub mod nodeslib; // TODO(Compiler) should be public?
mod parsing;
