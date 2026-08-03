//! Compiles user-authored node graphs (ISF shaders, switchers) into a
//! `compiler_backend::ir::IrnGraph`, which `compiler_backend::ir::lower` turns
//! into an `OpSequenceDesc` the `runtime` crate can execute. This is the
//! app-specific frontend; the IR and its lowering live in `compiler-backend`.
//!
//! Entry points: `isf::compile` (single ISF -> blackbox `IrNode`),
//! `link::link_chain` (compose nodes into a scene), `compile_switcher`
//! (multi-scene + post-layers). See `85-IrGraph and OpList.md` and
//! `93-Compiler Frontend Backend Split.md`.

mod bind_group_layouts;
mod color_spaces;
mod convert_depth_to_image;
mod convgraph;
mod fullscreen_pass;
mod glsl;
mod initial_color_attachment;
mod initial_depth_stencil_attachment;
mod parsing;
mod plug_inputs;
mod side_by_side;
mod square_render_size;
mod uniforms;

pub use bind_group_layouts::*;
pub use convert_depth_to_image::*;
pub use fullscreen_pass::*;
pub use glsl::{reflect_bind_group_layouts, reflect_ubo_layout};
pub use initial_color_attachment::*;
pub use initial_depth_stencil_attachment::*;
pub use plug_inputs::*;
pub use side_by_side::*;
pub use square_render_size::*;

pub mod compile_switcher;
pub mod isf;
pub mod link;
// TODO(Compiler) should be public?
pub mod nodeslib;
pub mod shadertoy;
