//! Compiles user-authored node graphs (ISF shaders, switchers) into a
//! `compiler_backend::ir::IrGraph`, which `compiler_backend::ir::codegen` turns
//! into an `RtFunctionDesc` the `runtime` crate can execute. This is the
//! app-specific frontend; the IR and its codegen live in `compiler-backend`.
//!
//! Entry point: `isf::DtnIsf` (an ISF shader as a composite node). See
//! `85-IrGraph and OpList.md` and `93-Compiler Frontend Backend Split.md`.

mod color_spaces;
mod convert;
mod convgraph;
mod dtn_depth_to_image;
mod dtn_fullscreen_pass;
mod dtn_geometry_pass;
mod dtn_initial_color_attachment;
mod dtn_initial_depth_stencil_attachment;
mod dtn_side_by_side;
mod dtn_square_render_size;
mod glsl;
mod parsing;
mod plug_inputs;
mod shader_interface;

pub use dtn_depth_to_image::*;
pub use dtn_fullscreen_pass::*;
pub use dtn_geometry_pass::*;
pub use dtn_initial_color_attachment::*;
pub use dtn_initial_depth_stencil_attachment::*;
pub use dtn_side_by_side::*;
pub use dtn_square_render_size::*;
pub use plug_inputs::*;
pub use shader_interface::{BindGroupLayouts, reflect_bind_group_layouts, reflect_ubo_layout};

// The layer/linker stack is disabled pending its full redesign (it predates the
// IR design and its only consumer, editor-dioxus, is excluded from the
// workspace). The files are kept intact for reference; they target APIs from
// before the composite-node model, so re-enabling them means updating them.
// pub mod compile_switcher;
// pub mod link;
pub mod isf;
// TODO(Compiler) should be public?
pub mod nodeslib;
pub mod renderer_3d;
pub mod shadertoy;
