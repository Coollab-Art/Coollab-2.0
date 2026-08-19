//! Composite nodes that stand for a whole piece of GPU rendering plumbing - a
//! fullscreen pass, a compute dispatch, a fresh cleared attachment, a depth
//! visualization - so a
//! caller wires one node instead of the dozen `ir_nodes` it expands into. None
//! of them survives expansion: they have no `IrNode` variant, which is what
//! separates this folder from `ir/ir_nodes/` (and why it sits outside `ir/` -
//! see `145-Compiler Crate Merge.md`).

mod dtn_all_in_one_compute_pass;
mod dtn_all_in_one_fullscreen_pass;
mod dtn_all_in_one_mesh_pass;
mod dtn_constant_sampler;
mod dtn_depth_to_image;
mod dtn_initial_color_attachment;
mod dtn_initial_depth_stencil_attachment;
mod dtn_side_by_side;

pub use dtn_all_in_one_compute_pass::*;
pub use dtn_all_in_one_fullscreen_pass::*;
pub use dtn_all_in_one_mesh_pass::*;
pub use dtn_constant_sampler::*;
pub use dtn_depth_to_image::*;
pub use dtn_initial_color_attachment::*;
pub use dtn_initial_depth_stencil_attachment::*;
pub use dtn_side_by_side::*;
