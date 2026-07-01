//! Compiles user-authored node graphs (ISF shaders, switchers) into a
//! `compiler_backend::ir::IrnGraph`, which `compiler_backend::ir::lower` turns
//! into an `OpSequenceDesc` the `runtime` crate can execute. This is the
//! app-specific frontend; the IR and its lowering live in `compiler-backend`.
//!
//! Entry points: `isf::compile` (single ISF -> `CompiledModule`),
//! `link::link_chain` (compose modules), `compile_switcher` (multi-scene +
//! post-layers). See `85-IrGraph and OpList.md` and
//! `93-Compiler Frontend Backend Split.md`.

mod color_spaces;
mod convgraph;
mod glsl;
mod parsing;

pub mod compile_switcher;
pub mod compiled_module;
pub mod isf;
pub mod link;
// TODO(Compiler) should be public?
pub mod nodeslib;
pub mod shadertoy;
