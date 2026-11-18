//! Composite nodes standing for an image-domain operation - loading an image
//! from disk, deriving a square render size - so a caller wires one node instead
//! of the several `ir_nodes` it expands into. None of them survives expansion:
//! they have no `IrNode` variant, which is what separates this folder from
//! `ir/ir_nodes/image/`. `flat_color` sits alongside them as free functions
//! rather than a node, because most of what wants it is a gated container's
//! fallback body, which has to be a `DataGraph`.

mod dtn_load_image;
mod dtn_square_render_size;
mod fitted_root;
mod flat_color;
mod rendered_image;

pub use dtn_load_image::*;
pub use dtn_square_render_size::*;
pub use fitted_root::*;
pub use flat_color::*;
pub use rendered_image::*;
