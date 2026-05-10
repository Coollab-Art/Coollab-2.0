//! Compiles user-authored node graphs (ISF shaders, layers, switchers) into a
//! `runtime_desc::RuntimeGraphDesc` that the `runtime` crate can execute. All
//! the heavy lifting (parsing ISF, generating shader code, packing bind groups,
//! topological ordering) happens here; the output is intentionally decoupled
//! from wgpu so this crate is pure GLSL/IR work. Entry points: `compile_isf`,
//! `compile_layers`, `compile_switcher`.

mod color_spaces;
pub mod compile_isf; // TODO(Compiler) should not be public
pub mod compile_layers;
pub mod compile_switcher;
mod convgraph;
mod error;
mod glsl_to_naga_module;
pub mod isf;
pub mod nodeslib; // TODO(Compiler) should be public?
mod parsing;
