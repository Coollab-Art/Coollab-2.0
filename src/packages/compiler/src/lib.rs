//! Compiles user-authored node graphs (ISF shaders, switchers) into a
//! `runtime_desc::RuntimeGraphDesc` that the `runtime` crate can execute.
//!
//! Entry points: `isf::compile` (single ISF -> `CompiledModule`),
//! `link::link_chain` (compose modules), `link::finalize_for_runtime`
//! (handoff to runtime), `compile_switcher` (multi-scene + post-layers).

mod color_spaces;
mod convgraph;
mod error;
mod glsl;
mod parsing;

pub mod compile_switcher;
pub mod compiled_module;
pub mod isf;
pub mod link;
pub mod nodeslib; // TODO(Compiler) should be public?
pub mod system_variables;
