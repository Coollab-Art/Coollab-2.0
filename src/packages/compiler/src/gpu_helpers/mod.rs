//! Composite nodes that stand for a whole piece of GPU rendering plumbing - a
//! fullscreen pass, a fresh cleared attachment, a depth visualization - so a
//! caller wires one node instead of the dozen `ir_nodes` it expands into. None
//! of them survives expansion: they have no `IrNode` variant, which is what
//! separates this folder from `ir/ir_nodes/` (and why it sits outside `ir/` -
//! see `141-Compiler Crate Merge.md`).

mod bind_group_layouts;
mod dtn_depth_to_image;
mod dtn_fullscreen_pass;
mod dtn_initial_color_attachment;
mod dtn_initial_depth_stencil_attachment;
mod dtn_side_by_side;
mod dtn_square_render_size;

pub use bind_group_layouts::*;
pub use dtn_depth_to_image::*;
pub use dtn_fullscreen_pass::*;
pub use dtn_initial_color_attachment::*;
pub use dtn_initial_depth_stencil_attachment::*;
pub use dtn_side_by_side::*;
pub use dtn_square_render_size::*;
